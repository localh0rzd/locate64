//! Keeps a Slint list model in step with new rows by changing it in place, so
//! that widgets made from unchanged rows (a focused text field) survive.

use slint::{Model, VecModel};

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
