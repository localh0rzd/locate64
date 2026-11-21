//! Keyboard, focus, scroll and context-menu glue between the window toolkit
//! and the search-window model, tested without a window.

use locate64_core::search_window::{
    Focus, Key, Modifiers, Platform, SearchWindow, SearchWindowEvent as Ev, Source,
};
use locate64_gui::input::{
    ContextMenuSync, FocusSync, KeyContext, KeyInput, Keyboard, ROW_HEIGHT_PX, ScrollSync,
    focused_row_index, model_key,
};
use slint::platform::Key as SKey;

fn text(key: SKey) -> String {
    char::from(key).to_string()
}

fn input(text: &str) -> KeyInput<'_> {
    KeyInput {
        text,
        control: false,
        shift: false,
        alt: false,
        meta: false,
    }
}

fn ctrl(text: &str) -> KeyInput<'_> {
    KeyInput {
        control: true,
        ..input(text)
    }
}

mod mapping {
    use super::*;

    #[test]
    fn printable_characters_and_the_named_keys_map_to_model_keys() {
        let key = |t: &str| model_key(&input(t), false).map(|(k, _)| k);
        assert_eq!(key("a"), Some(Key::Char('a')));
        assert_eq!(key("7"), Some(Key::Char('7')));
        assert_eq!(key("\u{e9}"), Some(Key::Char('\u{e9}')));
        assert_eq!(key(" "), Some(Key::Space));
        assert_eq!(key("\n"), Some(Key::Enter));
        assert_eq!(key("\r"), Some(Key::Enter));
        assert_eq!(key(&text(SKey::Escape)), Some(Key::Escape));
        assert_eq!(key(&text(SKey::UpArrow)), Some(Key::Up));
        assert_eq!(key(&text(SKey::DownArrow)), Some(Key::Down));
        assert_eq!(key(&text(SKey::F10)), Some(Key::F10));
        assert_eq!(key(&text(SKey::Menu)), Some(Key::Menu));
    }

    #[test]
    fn keys_the_model_does_not_know_are_not_forwarded() {
        for t in [
            text(SKey::Tab),
            text(SKey::Backspace),
            text(SKey::LeftArrow),
            text(SKey::Shift),
            text(SKey::Control),
            String::new(),
            "ab".to_string(),
        ] {
            assert_eq!(model_key(&input(&t), false), None, "{t:?}");
        }
    }

    #[test]
    fn modifiers_carry_over_on_other_platforms() {
        let k = KeyInput {
            control: true,
            shift: true,
            alt: false,
            meta: true,
            text: "a",
        };
        assert_eq!(
            model_key(&k, false),
            Some((
                Key::Char('a'),
                Modifiers {
                    ctrl: true,
                    shift: true,
                    alt: false,
                    meta: true
                }
            ))
        );
    }

    #[test]
    fn on_macos_the_toolkits_control_is_cmd_and_its_meta_is_control() {
        // The toolkit reports Command as `control` and Control as `meta`.
        let cmd_s = ctrl("s");
        let (_, m) = model_key(&cmd_s, true).unwrap();
        assert_eq!(
            m,
            Modifiers {
                meta: true,
                ..Modifiers::default()
            }
        );
        let control_s = KeyInput {
            meta: true,
            ..input("s")
        };
        let (_, m) = model_key(&control_s, true).unwrap();
        assert_eq!(
            m,
            Modifiers {
                ctrl: true,
                ..Modifiers::default()
            }
        );
    }

    #[test]
    fn ctrl_shift_tab_is_not_ctrl_y() {
        // The toolkit reports Backtab as U+0019, which is also Ctrl+Y as a control character.
        let backtab = text(SKey::Backtab);
        let k = KeyInput {
            shift: true,
            ..ctrl(&backtab)
        };
        assert_eq!(model_key(&k, false), None);
    }

    #[test]
    fn a_control_character_with_ctrl_held_is_its_letter() {
        // Some platforms report Ctrl+A as U+0001.
        assert_eq!(
            model_key(&ctrl("\u{1}"), false).map(|(k, _)| k),
            Some(Key::Char('a'))
        );
        assert_eq!(
            model_key(&ctrl("\u{2}"), false).map(|(k, _)| k),
            Some(Key::Char('b'))
        );
        // Enter stays Enter with Ctrl held.
        assert_eq!(
            model_key(&ctrl("\n"), false).map(|(k, _)| k),
            Some(Key::Enter)
        );
    }
}

mod routing {
    use super::*;

    fn window() -> SearchWindow {
        SearchWindow::new(vec![Source::local("home")], Platform::default())
    }

    fn with_history(entries: &[&str]) -> SearchWindow {
        let mut w = window();
        w.send(Ev::HistoryLoaded(
            entries.iter().map(|s| s.to_string()).collect(),
        ));
        w.send(Ev::HistoryRequested);
        assert!(w.view().history.is_some());
        w
    }

    fn view(w: &SearchWindow) -> KeyContext {
        KeyContext::of(&w.view())
    }

    #[test]
    fn every_key_is_forwarded_with_its_modifiers_and_left_to_the_toolkit() {
        let mut kb = Keyboard::new(false);
        let w = window();
        let routed = kb.route(&ctrl("b"), &view(&w), false);
        assert_eq!(
            routed.events,
            vec![Ev::KeyPressed {
                key: Key::Char('b'),
                modifiers: Modifiers {
                    ctrl: true,
                    ..Modifiers::default()
                }
            }]
        );
        assert!(!routed.accept, "the text field still edits with it");
    }

    #[test]
    fn keys_typed_into_a_chip_editor_are_not_routed_to_the_model() {
        let mut kb = Keyboard::new(false);
        let w = window();
        for t in ["\n".to_string(), text(SKey::Escape), "a".to_string()] {
            let routed = kb.route(&input(&t), &view(&w), true);
            assert!(routed.events.is_empty() && !routed.accept, "{t:?}");
        }
    }

    #[test]
    fn ctrl_b_through_the_model_toggles_the_sidebar() {
        let mut kb = Keyboard::new(false);
        let mut w = window();
        assert!(!w.view().sidebar.collapsed);
        for e in kb.route(&ctrl("b"), &view(&w), false).events {
            w.send(e);
        }
        assert!(w.view().sidebar.collapsed);
    }

    #[test]
    fn tab_accepts_the_first_suggestion() {
        let mut kb = Keyboard::new(false);
        let mut w = window();
        w.send(Ev::QueryChanged("si".into()));
        w.send(Ev::CursorMoved(2));
        let suggestions = w.view().suggestions;
        assert!(!suggestions.is_empty());
        let routed = kb.route(&input(&text(SKey::Tab)), &view(&w), false);
        assert_eq!(
            routed.events,
            vec![Ev::SuggestionAccepted(suggestions[0].clone())]
        );
        assert!(routed.accept);
    }

    #[test]
    fn tab_without_suggestions_is_left_to_the_toolkit() {
        let mut kb = Keyboard::new(false);
        let w = window();
        let routed = kb.route(&input(&text(SKey::Tab)), &view(&w), false);
        assert!(routed.events.is_empty());
        assert!(!routed.accept);
    }

    #[test]
    fn arrows_move_the_history_highlight_and_enter_picks_it() {
        let mut kb = Keyboard::new(false);
        let w = with_history(&["newest", "middle", "oldest"]);
        let v = view(&w);
        let down = text(SKey::DownArrow);
        let up = text(SKey::UpArrow);
        kb.sync(&v);
        assert_eq!(kb.history_highlight(), None);
        kb.route(&input(&down), &v, false);
        assert_eq!(kb.history_highlight(), Some(0));
        kb.route(&input(&down), &v, false);
        kb.route(&input(&down), &v, false);
        kb.route(&input(&down), &v, false);
        assert_eq!(kb.history_highlight(), Some(2), "stops at the last entry");
        kb.route(&input(&up), &v, false);
        assert_eq!(kb.history_highlight(), Some(1));
        let routed = kb.route(&input("\n"), &v, false);
        assert_eq!(routed.events, vec![Ev::HistoryItemChosen("middle".into())]);
        assert!(routed.accept);
    }

    #[test]
    fn enter_without_a_highlight_is_forwarded_and_the_arrows_still_reach_the_model() {
        let mut kb = Keyboard::new(false);
        let w = with_history(&["a"]);
        let routed = kb.route(&input("\n"), &view(&w), false);
        assert_eq!(
            routed.events,
            vec![Ev::KeyPressed {
                key: Key::Enter,
                modifiers: Modifiers::default()
            }]
        );
        let routed = kb.route(&input(&text(SKey::DownArrow)), &view(&w), false);
        assert!(matches!(
            routed.events[..],
            [Ev::KeyPressed { key: Key::Down, .. }]
        ));
    }

    #[test]
    fn the_highlight_is_revealed_once_per_change() {
        let mut kb = Keyboard::new(false);
        let w = with_history(&["a", "b", "c"]);
        let v = view(&w);
        let down = text(SKey::DownArrow);
        assert_eq!(kb.highlight_to_reveal(), None);
        kb.route(&input(&down), &v, false);
        assert_eq!(kb.highlight_to_reveal(), Some(0));
        assert_eq!(
            kb.highlight_to_reveal(),
            None,
            "later renders leave a wheel scroll alone"
        );
        kb.route(&input(&down), &v, false);
        assert_eq!(kb.highlight_to_reveal(), Some(1));
    }

    #[test]
    fn the_highlight_is_dropped_when_history_closes() {
        let mut kb = Keyboard::new(false);
        let mut w = with_history(&["a", "b"]);
        kb.route(&input(&text(SKey::DownArrow)), &view(&w), false);
        assert_eq!(kb.history_highlight(), Some(0));
        w.send(Ev::HistoryDismissed);
        kb.sync(&view(&w));
        assert_eq!(kb.history_highlight(), None);
    }

    #[test]
    fn typing_in_the_results_edits_the_query_and_moves_focus() {
        // A printable key with the results focused is turned into a Query edit by the model.
        let mut kb = Keyboard::new(false);
        let mut w = window();
        w.send(Ev::FocusChanged(Focus::Results));
        for e in kb.route(&input("x"), &view(&w), false).events {
            w.send(e);
        }
        let v = w.view();
        assert_eq!(v.query, "x");
        assert_eq!(v.focus, Focus::Query);
    }
}

mod focus {
    use super::*;

    #[test]
    fn a_focus_change_the_model_cannot_see_is_reported_once() {
        let mut sync = FocusSync::default();
        assert_eq!(
            sync.reported(Focus::Query),
            None,
            "the window starts in the Query field"
        );
        assert_eq!(
            sync.reported(Focus::Panel),
            Some(Ev::FocusChanged(Focus::Panel))
        );
        assert_eq!(sync.reported(Focus::Panel), None);
    }

    #[test]
    fn focus_can_be_applied_again_after_its_widget_was_destroyed() {
        let mut sync = FocusSync::default();
        sync.to_apply(Focus::Results);
        assert_eq!(sync.reapply(), Focus::Results);
        assert_eq!(sync.reapply(), Focus::Results, "every time");
    }

    #[test]
    fn the_models_focus_is_applied_only_when_it_differs_from_where_focus_is() {
        let mut sync = FocusSync::default();
        assert_eq!(sync.to_apply(Focus::Query), None);
        assert_eq!(sync.to_apply(Focus::Results), Some(Focus::Results));
        assert_eq!(sync.to_apply(Focus::Results), None);
        // The toolkit then reports the focus it moved: no echo to the model.
        assert_eq!(sync.reported(Focus::Results), None);
    }
}

mod scrolling {
    use super::*;

    const H: f32 = ROW_HEIGHT_PX;

    #[test]
    fn a_scroll_reports_the_top_row_and_how_many_rows_are_visible() {
        let mut s = ScrollSync::default();
        assert_eq!(
            s.report(0.0, 10.0 * H),
            Some(Ev::ScrollPositionChanged {
                top_row: 0,
                visible_rows: 10
            })
        );
        assert_eq!(
            s.report(3.0 * H + 5.0, 10.0 * H + 1.0),
            Some(Ev::ScrollPositionChanged {
                top_row: 3,
                visible_rows: 11
            })
        );
    }

    #[test]
    fn an_unchanged_position_is_not_reported_again_but_a_resize_is() {
        let mut s = ScrollSync::default();
        s.report(0.0, 10.0 * H);
        assert_eq!(s.report(5.0, 10.0 * H), None, "still the same top row");
        assert_eq!(
            s.report(5.0, 20.0 * H),
            Some(Ev::ScrollPositionChanged {
                top_row: 0,
                visible_rows: 20
            })
        );
    }

    #[test]
    fn the_list_follows_the_models_scroll_top_but_not_its_own_scrolling() {
        let mut s = ScrollSync::default();
        s.report(3.0 * H + 7.0, 10.0 * H);
        assert_eq!(
            s.follow(3),
            None,
            "the model only echoes what the list shows"
        );
        // The part of a row already scrolled past is kept, so the anchor row does not jump.
        assert_eq!(s.follow(8), Some(8.0 * H + 7.0));
        assert_eq!(s.follow(8), None);
        // After following, the list's own report of that position is no news.
        assert_eq!(s.report(8.0 * H + 7.0, 10.0 * H), None);
    }

    #[test]
    fn a_row_out_of_view_is_scrolled_into_view_and_reported_afterwards() {
        let mut s = ScrollSync::default();
        s.report(10.0 * H, 5.0 * H);
        // Above the view: its top edge goes to the top.
        assert_eq!(s.reveal(4), Some(4.0 * H));
        // Below: its bottom edge goes to the bottom.
        assert_eq!(s.reveal(20), Some(16.0 * H));
        // Already in view: nothing to do.
        assert_eq!(s.reveal(18), None);
        assert_eq!(
            s.report(16.0 * H, 5.0 * H),
            Some(Ev::ScrollPositionChanged {
                top_row: 16,
                visible_rows: 5
            })
        );
    }

    #[test]
    fn a_reveal_the_model_has_not_heard_of_is_not_undone_by_the_next_render() {
        let mut s = ScrollSync::default();
        s.report(0.0, 5.0 * H);
        assert_eq!(s.follow(0), None);
        // A second Down before the first reveal was reported: the model still says 0.
        assert_eq!(s.reveal(10), Some(6.0 * H));
        assert_eq!(s.follow(0), None, "the model's value did not change");
        assert_eq!(s.reveal(11), Some(7.0 * H));
    }

    #[test]
    fn a_scroll_the_model_has_not_heard_of_is_not_undone_by_a_stream_batch() {
        let mut s = ScrollSync::default();
        s.report(0.0, 5.0 * H);
        assert_eq!(s.follow(0), None);
        // The user wheel-scrolls; a batch that inserted nothing above renders before the report lands.
        s.report(10.0 * H, 5.0 * H);
        assert_eq!(s.follow(0), None);
        // A batch that did insert above moves the model's value: then the list follows.
        assert_eq!(s.follow(3), Some(3.0 * H));
    }

    #[test]
    fn a_partly_visible_bottom_row_is_not_in_view() {
        let mut s = ScrollSync::default();
        // Rows 10..14 are whole, row 15 is half in view.
        s.report(10.0 * H, 5.5 * H);
        assert_eq!(s.reveal(14), None);
        assert_eq!(s.reveal(15), Some(10.5 * H));
    }

    #[test]
    fn a_partly_visible_top_row_is_scrolled_to_its_top() {
        use locate64_gui::input::reveal_offset;
        assert_eq!(reveal_offset(10.0 * H + 5.0, 5.0 * H, 10), Some(10.0 * H));
        assert_eq!(reveal_offset(10.0 * H, 5.0 * H, 10), None);
    }

    #[test]
    fn the_focused_row_is_found_by_hit_identity() {
        use locate64_core::search_window::{HitKey, SourceId};
        let mut w = SearchWindow::new(vec![Source::local("home")], Platform::default());
        w.send(Ev::QueryChanged(String::new()));
        let key = HitKey::new(SourceId::new("home"), "/x");
        assert_eq!(focused_row_index(&w.view().rows, Some(&key)), None);
        assert_eq!(focused_row_index(&w.view().rows, None), None);
    }
}

mod context_menu {
    use super::*;
    use locate64_gui::input::MenuChange;

    #[test]
    fn the_menu_opens_and_closes_with_the_model() {
        let mut m = ContextMenuSync::default();
        assert_eq!(m.apply(false), MenuChange::None);
        assert_eq!(m.apply(true), MenuChange::Open);
        assert_eq!(m.apply(true), MenuChange::None);
        assert_eq!(m.apply(false), MenuChange::Close);
    }

    #[test]
    fn a_menu_that_closes_by_itself_is_reported_to_the_model_once() {
        let mut m = ContextMenuSync::default();
        m.apply(true);
        assert_eq!(m.dismissed(), Some(Ev::ContextMenuDismissed));
        assert_eq!(m.dismissed(), None);
    }

    #[test]
    fn a_menu_the_model_closed_is_not_reported_as_dismissed() {
        let mut m = ContextMenuSync::default();
        m.apply(true);
        assert_eq!(m.apply(false), MenuChange::Close);
        assert_eq!(m.dismissed(), None);
    }
}

#[test]
fn the_arrow_keys_reach_every_history_entry() {
    let mut kb = Keyboard::new(false);
    let mut w = SearchWindow::new(vec![Source::local("home")], Platform::default());
    let many: Vec<String> = (0..30).map(|i| format!("q{i}")).collect();
    w.send(Ev::HistoryLoaded(many));
    w.send(Ev::HistoryRequested);
    let ctx = KeyContext::of(&w.view());
    assert_eq!(ctx.history.as_ref().unwrap().len(), 30);
    let down = char::from(SKey::DownArrow).to_string();
    for _ in 0..40 {
        kb.route(&input(&down), &ctx, false);
    }
    assert_eq!(kb.history_highlight(), Some(29));
}

#[test]
fn the_history_dropdown_is_as_high_as_its_entries_up_to_a_limit() {
    use locate64_gui::input::{HISTORY_MAX_HEIGHT_PX, history_height};
    assert_eq!(history_height(0), 0.0);
    assert_eq!(history_height(3), 3.0 * ROW_HEIGHT_PX);
    assert_eq!(history_height(100), HISTORY_MAX_HEIGHT_PX);
}
