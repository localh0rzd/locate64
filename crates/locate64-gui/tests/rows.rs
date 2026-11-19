use locate64_gui::rows::sync_rows;
use slint::{Model, VecModel};

fn contents(m: &VecModel<String>) -> Vec<String> {
    m.iter().collect()
}

fn rows(v: &[&str]) -> Vec<String> {
    v.iter().map(|s| s.to_string()).collect()
}

#[test]
fn rows_grow_shrink_and_change_in_place() {
    let m = VecModel::from(rows(&["a", "b"]));
    sync_rows(&m, rows(&["a", "x", "c"]));
    assert_eq!(contents(&m), ["a", "x", "c"]);
    sync_rows(&m, rows(&["a"]));
    assert_eq!(contents(&m), ["a"]);
    sync_rows(&m, rows(&[]));
    assert_eq!(contents(&m), Vec::<String>::new());
}
