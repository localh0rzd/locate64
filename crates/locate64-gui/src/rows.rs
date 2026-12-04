//! Keeps a Slint list model in step with new rows by changing it in place, so
//! that widgets made from unchanged rows (a focused text field) survive.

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
