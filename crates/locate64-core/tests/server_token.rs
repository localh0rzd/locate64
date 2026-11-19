use locate64_core::{normalise_server_url, token_file_path};
use std::path::Path;

#[test]
fn normalising_trims_slashes_and_lowercases_the_host() {
    assert_eq!(
        normalise_server_url("HTTP://Srv.Test/"),
        Some("http://srv.test".into())
    );
    assert_eq!(normalise_server_url("ftp://x"), None);
}

#[test]
fn token_file_lives_in_a_tokens_dir_named_by_the_normalised_url() {
    let a = token_file_path(Path::new("/cfg"), "http://srv.test/");
    assert_eq!(a, token_file_path(Path::new("/cfg"), "http://srv.test"));
    assert_eq!(a, Path::new("/cfg/tokens/http%3A%2F%2Fsrv.test"));
}

#[test]
fn different_servers_get_different_token_files() {
    assert_ne!(
        token_file_path(Path::new("/cfg"), "http://a:1"),
        token_file_path(Path::new("/cfg"), "http://a_1")
    );
}
