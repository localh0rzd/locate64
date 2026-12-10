//! Glue between the window toolkit's input and the search-window model:
//! key mapping and routing, focus, scroll position and the context menu. The
//! model decides what keys mean; this only translates and keeps the two sides
//! from echoing each other. No window code, so it is testable headless.

use locate64_core::search_window::{
    Focus, HitKey, Key, Modifiers, Row, SearchWindow, SearchWindowEvent, ViewState,
};
use slint::platform::Key as SlintKey;

/// A key press as the toolkit reports it.
#[derive(Clone, Copy, Debug)]
pub struct KeyInput<'a> {
    /// The key's text: the character, or a private-use code for named keys.
    pub text: &'a str,
    /// The toolkit's `control` (Command on macOS).
    pub control: bool,
    pub shift: bool,
    pub alt: bool,
    /// The toolkit's `meta` (Control on macOS).
    pub meta: bool,
}

/// The model's key and modifiers for `input`; `None` for keys the model does
/// not know (Backspace, Left, modifier keys alone, composed text).
/// On macOS the toolkit swaps Control and Command, so they swap back.
pub fn model_key(input: &KeyInput<'_>, macos: bool) -> Option<(Key, Modifiers)> {
    let mut chars = input.text.chars();
    let c = chars.next().filter(|_| chars.next().is_none())?;
    let key = if c == '\n' || c == '\r' {
        Key::Enter
    } else if c == ' ' {
        Key::Space
    } else if c == char::from(SlintKey::Tab) {
        Key::Tab
    } else if c == char::from(SlintKey::Escape) {
        Key::Escape
    } else if c == char::from(SlintKey::UpArrow) {
        Key::Up
    } else if c == char::from(SlintKey::DownArrow) {
        Key::Down
    } else if c == char::from(SlintKey::F10) {
        Key::F10
    } else if c == char::from(SlintKey::Menu) {
        Key::Menu
    } else if matches!(c, '\u{e000}'..='\u{f8ff}') {
        return None; // another named key
    } else if c.is_control() {
        // Some platforms report Ctrl+A as U+0001.
        let letter = match c {
            // Not Tab, Backspace or Backtab (U+0019, Ctrl+Shift+Tab).
            '\u{1}'..='\u{1a}'
                if c != '\t'
                    && c != '\u{8}'
                    && c != char::from(SlintKey::Backtab)
                    && (input.control || input.meta) =>
            {
                char::from(b'a' + (c as u8 - 1))
            }
            _ => return None,
        };
        Key::Char(letter)
    } else {
        Key::Char(c)
    };
    let (ctrl, meta) = if macos {
        (input.meta, input.control)
    } else {
        (input.control, input.meta)
    };
    Some((
        key,
        Modifiers {
            ctrl,
            shift: input.shift,
            alt: input.alt,
            meta,
        },
    ))
}

/// What to do with one key press.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Routed {
    /// Events for the model, in order.
    pub events: Vec<SearchWindowEvent>,
    /// The key was used here: the focused widget must not see it. Otherwise
    /// the text field edits with it as usual.
    pub accept: bool,
    /// Plain F10: the host opens the menu bar (Slint's own bar has no key to open it).
    pub open_menu_bar: bool,
}

/// What the window needs to know of the view outside key routing (the
/// suggestion and History dropdown clicks): small, so the host can keep a
/// copy from the last render instead of rebuilding the view per click.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct KeyContext {
    pub focus: Focus,
    pub suggestions: Vec<String>,
    /// The History entries while the dropdown is open.
    pub history: Option<Vec<String>>,
}

impl KeyContext {
    pub fn of(view: &ViewState) -> KeyContext {
        KeyContext {
            focus: view.focus,
            suggestions: view.suggestions.clone(),
            history: view.history.clone(),
        }
    }
}

fn is_alt(text: &str) -> bool {
    text == char::from(SlintKey::Alt).to_string()
}

/// Where the first title of the menu bar sits (window coordinates, logical px).
pub const FIRST_MENU_TITLE: (f32, f32) = (20.0, 14.0);

/// Opens the first menu of the window's menu bar. Slint 1.19's bar drawn in the window has no key
/// to open it, so this clicks its first title, then moves the pointer off it so the title does
/// not stay highlighted.
pub fn open_menu_bar(window: &slint::Window) {
    use slint::platform::{PointerEventButton, WindowEvent};
    let position = slint::LogicalPosition::new(FIRST_MENU_TITLE.0, FIRST_MENU_TITLE.1);
    window.dispatch_event(WindowEvent::PointerMoved { position });
    window.dispatch_event(WindowEvent::PointerPressed {
        position,
        button: PointerEventButton::Left,
    });
    window.dispatch_event(WindowEvent::PointerReleased {
        position,
        button: PointerEventButton::Left,
    });
    window.dispatch_event(WindowEvent::PointerExited);
}

/// Routes key presses: every key goes to the model, which owns what it means
/// (the History dropdown's highlight and Tab completion included); the
/// toolkit's text field sees only the keys the model does not claim.
pub struct Keyboard {
    macos: bool,
    /// Slint draws the menu bar in the window (Linux): F10 and a lone Alt open it by clicking
    /// its first title. A native bar (Windows, macOS) opens itself, and that click would hit
    /// the toolbar instead.
    drawn_menu_bar: bool,
    /// Alt went down and nothing else happened since: its release opens the menu bar.
    alt_alone: bool,
    /// The highlight the dropdown was last scrolled to.
    revealed: Option<usize>,
}

impl Keyboard {
    pub fn new(macos: bool) -> Keyboard {
        Keyboard {
            macos,
            drawn_menu_bar: false,
            alt_alone: false,
            revealed: None,
        }
    }

    /// Says whether Slint draws the menu bar in the window, so the host has to open it.
    pub fn with_drawn_menu_bar(mut self, drawn: bool) -> Keyboard {
        self.drawn_menu_bar = drawn;
        self
    }

    /// Something other than the Alt key happened (a pointer press, focus moved or left the
    /// window: Alt+Tab): a release of Alt no longer opens the menu bar.
    pub fn interrupted(&mut self) {
        self.alt_alone = false;
    }

    /// Routes one key release; true when the host opens the menu bar: a lone Alt was released.
    pub fn released(&mut self, text: &str) -> bool {
        let lone = self.alt_alone && is_alt(text);
        if is_alt(text) {
            self.alt_alone = false;
        }
        lone
    }

    /// The model's highlighted History entry (`ViewState::history_highlight`),
    /// once per change: the dropdown scrolls to it then and only then, so a
    /// wheel scroll is not pulled back by later renders.
    pub fn highlight_to_reveal(&mut self, highlight: Option<usize>) -> Option<usize> {
        if highlight == self.revealed {
            return None;
        }
        self.revealed = highlight;
        highlight
    }

    /// Routes one key press. `text_editing` is true while a text editor other
    /// than the Query field (the chip value editor) has the keys: they are
    /// not the model's.
    pub fn route(
        &mut self,
        input: &KeyInput<'_>,
        window: &SearchWindow,
        text_editing: bool,
    ) -> Routed {
        let unclaimed = Routed {
            events: Vec::new(),
            accept: false,
            open_menu_bar: false,
        };
        // Alt pressed on its own (key repeat keeps it so); any other key spoils it.
        self.alt_alone = self.drawn_menu_bar && is_alt(input.text);
        if text_editing {
            return unclaimed;
        }
        let Some((key, modifiers)) = model_key(input, self.macos) else {
            return unclaimed;
        };
        if self.drawn_menu_bar && key == Key::F10 && modifiers == Modifiers::default() {
            return Routed {
                events: Vec::new(),
                accept: true,
                open_menu_bar: true,
            };
        }
        Routed {
            events: vec![SearchWindowEvent::KeyPressed { key, modifiers }],
            accept: window.claims_key(key, modifiers),
            open_menu_bar: false,
        }
    }
}

/// Keeps track of where focus is, so that a focus change reported by the
/// toolkit is told to the model once, and one the model asked for is applied
/// once (and not echoed back).
#[derive(Debug, Default)]
pub struct FocusSync {
    current: Focus,
}

impl FocusSync {
    /// The toolkit moved focus to `focus`: the event to send, unless the
    /// model already knows.
    pub fn reported(&mut self, focus: Focus) -> Option<SearchWindowEvent> {
        (focus != self.current).then(|| {
            self.current = focus;
            SearchWindowEvent::FocusChanged(focus)
        })
    }

    /// The focus to apply again unconditionally, after the widget that held it
    /// was destroyed (the chip editor): nothing is focused then and no key
    /// would reach the window.
    pub fn reapply(&self) -> Focus {
        self.current
    }

    /// The model's focus after an event: `Some` when the toolkit has to move
    /// focus there.
    pub fn to_apply(&mut self, model: Focus) -> Option<Focus> {
        (model != self.current).then(|| {
            self.current = model;
            model
        })
    }
}

/// Runs `f` one event-loop turn later. Slint closes a menu after its item's event, so a menu that
/// an item's action opens again is shown from here, and the same for the menu bar (like
/// `open_menu_bar_later`).
pub fn defer_to_next_turn(f: impl FnOnce() + 'static) {
    slint::Timer::single_shot(std::time::Duration::ZERO, f);
}

/// Height of one row of the results list, in logical pixels.
pub const ROW_HEIGHT_PX: f32 = 22.0;

/// The tallest the History dropdown gets, in pixels; longer History scrolls.
pub const HISTORY_MAX_HEIGHT_PX: f32 = 220.0;

/// The height of a History dropdown with `entries` entries.
pub fn history_height(entries: usize) -> f32 {
    (entries as f32 * ROW_HEIGHT_PX).min(HISTORY_MAX_HEIGHT_PX)
}

/// The scroll offset that brings row `row` fully into a viewport of
/// `viewport_px` scrolled to `offset_px`; `None` when the row is fully in
/// view. A partly visible row is not in view.
pub fn reveal_offset(offset_px: f32, viewport_px: f32, row: usize) -> Option<f32> {
    let top = row as f32 * ROW_HEIGHT_PX;
    let bottom = top + ROW_HEIGHT_PX;
    if top < offset_px {
        Some(top)
    } else if bottom > offset_px + viewport_px {
        Some((bottom - viewport_px).max(0.0))
    } else {
        None
    }
}

/// Converts between the list's pixel scroll offset and the model's row
/// numbers, and decides when the list has to be moved.
#[derive(Debug, Default)]
pub struct ScrollSync {
    /// Distance scrolled, in pixels.
    offset_px: f32,
    /// Visible height, in pixels.
    viewport_px: f32,
    /// What the model was last told: top row and visible rows.
    told: Option<(usize, usize)>,
    /// The `scroll_top` the model had at the last `follow`.
    seen_model_top: Option<usize>,
}

impl ScrollSync {
    fn top(&self) -> usize {
        (self.offset_px / ROW_HEIGHT_PX).floor() as usize
    }

    /// The list scrolled or changed size (also called once after its first
    /// layout). `offset_px` is the distance scrolled, `viewport_px` the
    /// visible height. `None` when the model already knows.
    pub fn report(&mut self, offset_px: f32, viewport_px: f32) -> Option<SearchWindowEvent> {
        self.offset_px = offset_px.max(0.0);
        self.viewport_px = viewport_px.max(0.0);
        let now = (
            self.top(),
            (self.viewport_px / ROW_HEIGHT_PX).ceil() as usize,
        );
        (self.told != Some(now)).then(|| {
            self.told = Some(now);
            SearchWindowEvent::ScrollPositionChanged {
                top_row: now.0,
                visible_rows: now.1,
            }
        })
    }

    /// The model's `scroll_top`: the new scroll offset in pixels when the list
    /// does not show that row at its top yet. The part of the top row already
    /// scrolled past is kept, so the anchor row does not jump.
    /// Only a change of the model's value moves the list: a scroll or reveal
    /// the model has not heard of yet must not be undone by a render.
    pub fn follow(&mut self, scroll_top: usize) -> Option<f32> {
        if self.seen_model_top.replace(scroll_top) == Some(scroll_top) {
            return None;
        }
        let top = self.top();
        if scroll_top == top {
            return None;
        }
        let fraction = self.offset_px - top as f32 * ROW_HEIGHT_PX;
        self.offset_px = scroll_top as f32 * ROW_HEIGHT_PX + fraction;
        self.told = self.told.map(|(_, visible)| (scroll_top, visible));
        Some(self.offset_px)
    }

    /// Scrolls `row` into view: the new offset, or `None` when it shows whole.
    pub fn reveal(&mut self, row: usize) -> Option<f32> {
        let offset = reveal_offset(self.offset_px, self.viewport_px, row)?;
        self.offset_px = offset;
        Some(offset)
    }
}

/// The index of the focused Hit among `rows`.
pub fn focused_row_index(rows: &[Row], focused: Option<&HitKey>) -> Option<usize> {
    let focused = focused?;
    rows.iter().position(|r| &r.key() == focused)
}

/// What to do to the context menu popup.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuChange {
    None,
    Open,
    Close,
}

/// Keeps the context menu popup in step with the model's `context_menu_open`.
#[derive(Debug, Default)]
pub struct ContextMenuSync {
    open: bool,
}

impl ContextMenuSync {
    /// The model's `context_menu_open` after an event.
    pub fn apply(&mut self, model_open: bool) -> MenuChange {
        let change = match (self.open, model_open) {
            (false, true) => MenuChange::Open,
            (true, false) => MenuChange::Close,
            _ => MenuChange::None,
        };
        self.open = model_open;
        change
    }

    /// The model has the menu open (and the popup is, or is about to be, shown).
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// The popup closed by itself (a click outside, focus lost): the event to
    /// send, unless the model closed it.
    pub fn dismissed(&mut self) -> Option<SearchWindowEvent> {
        std::mem::take(&mut self.open).then_some(SearchWindowEvent::ContextMenuDismissed)
    }
}
