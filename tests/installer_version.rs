//! The installer downloads the prebuilt binary of its own VERSION, so it must
//! match Cargo.toml or standalone installs keep getting an older release.
#[test]
fn installer_version_matches_cargo() {
    let sh = include_str!("../install.sh");
    let v = sh
        .lines()
        .find_map(|l| l.strip_prefix("VERSION="))
        .map(|v| v.trim().trim_matches('"'))
        .expect("install.sh has a VERSION=\"...\" line");
    assert_eq!(v, env!("CARGO_PKG_VERSION"), "install.sh VERSION");
}
