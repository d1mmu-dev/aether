//! Every environment variable the server reads is described in the README (audit E-10).

/// `"NAME"` literals in upper snake case: the variable names the code reads.
fn names_in(source: &str) -> std::collections::BTreeSet<String> {
    let mut names = std::collections::BTreeSet::new();
    for part in source.split('"').skip(1).step_by(2) {
        let looks_like_env = part.len() > 3
            && part.contains('_')
            && part
                .chars()
                .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_');
        if looks_like_env {
            names.insert(part.to_string());
        }
    }
    names
}

#[test]
fn every_variable_read_is_in_the_readme() {
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");
    let readme = std::fs::read_to_string(format!("{root}/README.md")).unwrap();
    let mut read = std::collections::BTreeSet::new();
    for file in [
        "crates/aether-core/src/config.rs",
        "crates/aether-server/src/ml_server.rs",
    ] {
        let source = std::fs::read_to_string(format!("{root}/{file}")).unwrap();
        // Only the code: the tests below `#[cfg(test)]` name variables of their own.
        let code = source.split("#[cfg(test)]").next().unwrap();
        read.extend(names_in(code));
    }
    let missing: Vec<_> = read
        .iter()
        .filter(|name| !readme.contains(&format!("`{name}`")))
        .collect();
    assert!(
        missing.is_empty(),
        "not described in README.md: {missing:?}"
    );
}
