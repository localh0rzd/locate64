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

mod models {
    use super::rows;
    use locate64_gui::rows::{same_strings, sync_model, sync_model_keeping};
    use slint::{Model, ModelRc, SharedString, VecModel};

    fn strings(v: &[&str]) -> ModelRc<SharedString> {
        ModelRc::new(VecModel::from(
            v.iter().map(|s| SharedString::from(*s)).collect::<Vec<_>>(),
        ))
    }

    fn items(m: &ModelRc<String>) -> Vec<String> {
        m.iter().collect()
    }

    #[test]
    fn a_default_model_is_replaced_by_a_new_vec_model_with_the_rows() {
        let current = ModelRc::<String>::default();
        let made = sync_model(&current, rows(&["a", "b"]));
        assert_eq!(items(&made), ["a", "b"]);
        assert!(made.as_any().downcast_ref::<VecModel<String>>().is_some());
    }

    #[test]
    fn a_second_call_updates_and_returns_the_same_model() {
        let first = sync_model(&ModelRc::default(), rows(&["a", "b"]));
        let second = sync_model(&first, rows(&["a", "c", "d"]));
        assert_eq!(items(&second), ["a", "c", "d"]);
        assert_eq!(first, second);
    }

    #[test]
    fn a_model_shrinks_to_empty_and_grows_back_as_the_same_model() {
        let first = sync_model(&ModelRc::default(), rows(&["a"]));
        let empty = sync_model(&first, Vec::new());
        assert_eq!(items(&empty), Vec::<String>::new());
        let again = sync_model(&empty, rows(&["z", "y"]));
        assert_eq!(items(&again), ["z", "y"]);
        assert_eq!(first, again);
    }

    #[test]
    fn strings_are_the_same_model_only_when_equal() {
        let current = strings(&["a", "b"]);
        assert_eq!(same_strings(&current, &strings(&["a", "b"])), current);
        let changed = strings(&["a", "x"]);
        assert_eq!(same_strings(&current, &changed), changed);
        let empty = strings(&[]);
        assert_eq!(same_strings(&empty, &strings(&[])), empty);
        assert_eq!(same_strings(&current, &empty), empty);
    }

    #[test]
    fn a_nested_model_is_kept_when_equal_and_replaced_when_changed() {
        type Line = (String, ModelRc<SharedString>);
        let keep = |old: &Line, new: &mut Line| new.1 = same_strings(&old.1, &new.1);
        let line = |labels: &[&str]| ("l".to_string(), strings(labels));
        let first = sync_model_keeping(&ModelRc::default(), vec![line(&["a"])], keep);
        let kept = first.row_data(0).unwrap().1;
        let same = sync_model_keeping(&first, vec![line(&["a"])], keep);
        assert_eq!(same.row_data(0).unwrap().1, kept);
        let changed = sync_model_keeping(&same, vec![line(&["b"])], keep);
        let now = changed.row_data(0).unwrap().1;
        assert_ne!(now, kept);
        assert_eq!(now.row_data(0).unwrap(), "b");
    }
}
