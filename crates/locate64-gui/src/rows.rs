//! Keeps a Slint list model in step with new rows by changing it in place, so
//! that widgets made from unchanged rows (a focused text field) survive.

use std::rc::Rc;

use slint::{Model, ModelRc, SharedString, VecModel};

/// Makes `model` hold `rows`: rewrites only the rows that differ, then adds
/// or removes at the end.
pub fn sync_rows<T: Clone + PartialEq + 'static>(model: &VecModel<T>, rows: Vec<T>) {
    let common = model.row_count().min(rows.len());
    while model.row_count() > rows.len() {
        model.remove(model.row_count() - 1);
    }
    let mut rows = rows.into_iter();
    for i in 0..common {
        let row = rows.next().expect("common rows");
        if model.row_data(i).as_ref() != Some(&row) {
            model.set_row_data(i, row);
        }
    }
    for row in rows {
        model.push(row);
    }
}

/// Like [`sync_rows`], for rows that have an identity: `old` are the keys of the rows the model
/// holds now (as the last call left them), `rows` the new rows with theirs. A row that stays keeps
/// its widget, whatever is inserted or removed before it, so a focused text field stays with its
/// row instead of moving to the row that took its place. Returns the new keys.
pub fn sync_keyed_rows<K: PartialEq + Clone, T: Clone + PartialEq + 'static>(
    model: &VecModel<T>,
    old: &[K],
    rows: Vec<(K, T)>,
) -> Vec<K> {
    // not in step with the model (never synced by key): by place
    if old.len() != model.row_count() {
        let keys = rows.iter().map(|(k, _)| k.clone()).collect();
        sync_rows(model, rows.into_iter().map(|(_, r)| r).collect());
        return keys;
    }
    let mut kept: Vec<K> = old.to_vec();
    // what is gone, or moved (taken out here and put in again at its new place)
    let mut after: Option<usize> = None;
    let mut at = 0;
    while at < kept.len() {
        let wanted = rows.iter().position(|(k, _)| *k == kept[at]);
        match wanted {
            Some(w) if after.is_none_or(|a| w > a) => {
                after = Some(w);
                at += 1;
            }
            _ => {
                kept.remove(at);
                model.remove(at);
            }
        }
    }
    for (i, (key, row)) in rows.iter().enumerate() {
        if kept.get(i) == Some(key) {
            if model.row_data(i).as_ref() != Some(row) {
                model.set_row_data(i, row.clone());
            }
        } else {
            kept.insert(i, key.clone());
            model.insert(i, row.clone());
        }
    }
    rows.into_iter().map(|(k, _)| k).collect()
}

/// The model to set on a window property for `rows`: the property's current model, updated in
/// place, when it is one of ours. Setting a new model makes Slint recreate every repeated item,
/// which kills a popup declared inside one and drops a press that is waiting for its release.
pub fn sync_model<T: Clone + PartialEq + 'static>(
    current: &ModelRc<T>,
    rows: Vec<T>,
) -> ModelRc<T> {
    sync_model_keeping(current, rows, |_, _| {})
}

/// Like [`sync_model`]; `keep` is told each new row and the current row at its place (before the
/// update), to carry over what a row holds that compares by identity, such as a nested model.
pub fn sync_model_keeping<T: Clone + PartialEq + 'static>(
    current: &ModelRc<T>,
    mut rows: Vec<T>,
    keep: impl Fn(&T, &mut T),
) -> ModelRc<T> {
    let Some(model) = current.as_any().downcast_ref::<VecModel<T>>() else {
        return ModelRc::new(VecModel::from(rows));
    };
    for (i, row) in rows.iter_mut().enumerate() {
        if let Some(old) = model.row_data(i) {
            keep(&old, row);
        }
    }
    sync_rows(model, rows);
    current.clone()
}

/// The nested list models of an outer model's rows, one per row, kept across calls: a row whose
/// nested list changes gets the same model back, changed in place, so Slint keeps the widgets made
/// from it (a tile's `TouchArea` remembers the first click of a double-click). A new model in the
/// row would make them anew.
pub struct NestedModels<T> {
    models: std::cell::RefCell<std::collections::HashMap<usize, Rc<VecModel<T>>>>,
}

/// Rows kept before the models are dropped and made anew (only rows scrolled past are lost).
const NESTED_MODELS_KEPT: usize = 512;

impl<T: Clone + PartialEq + 'static> NestedModels<T> {
    pub fn new() -> Self {
        NestedModels {
            models: Default::default(),
        }
    }

    /// The model of row `row`, now holding `items`.
    pub fn model(&self, row: usize, items: Vec<T>) -> ModelRc<T> {
        let mut models = self.models.borrow_mut();
        if models.len() >= NESTED_MODELS_KEPT && !models.contains_key(&row) {
            models.clear();
        }
        let model = models
            .entry(row)
            .or_insert_with(|| Rc::new(VecModel::default()))
            .clone();
        drop(models);
        sync_rows(&model, items);
        ModelRc::from(model)
    }
}

impl<T: Clone + PartialEq + 'static> Default for NestedModels<T> {
    fn default() -> Self {
        Self::new()
    }
}

/// `new`, or `current` when both list the same strings: a nested model is compared by identity,
/// so a list that did not change must stay the same model.
pub fn same_strings(
    current: &ModelRc<SharedString>,
    new: &ModelRc<SharedString>,
) -> ModelRc<SharedString> {
    if current.iter().eq(new.iter()) {
        current.clone()
    } else {
        new.clone()
    }
}

/// A list model of `items` for a `[string]` property.
pub fn strings<S: Into<SharedString>>(items: impl IntoIterator<Item = S>) -> ModelRc<SharedString> {
    let data: Vec<SharedString> = items.into_iter().map(Into::into).collect();
    ModelRc::new(VecModel::from(data))
}
