//! The Rust the lexicons make (`src/schema`), as atproto-lex builds it by
//! `lexicons.build.json`, and the others' lexicons copied under
//! `lexicons/upstream`, as `lexicons.json` pins them: each test fails once
//! a lexicon changes and the code, or its pin, is not made again. `just
//! codegen` makes both again, running these with `GROUP_HOST_LEX_BUILD`
//! set.

use atproto_lex::install::{Install, Source, install};
use atproto_lex::{Config, Options, build, check, config};
use std::path::{Path, PathBuf};

/// Set, the tests write what they would check.
const BUILD: &str = "GROUP_HOST_LEX_BUILD";

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

#[test]
fn the_generated_code_is_what_the_lexicons_make() {
    let config = Config::read(&root().join(config::FILE)).unwrap().unwrap();
    let out = config
        .out
        .expect("lexicons.build.json names where the code goes");
    let options = Options {
        filter: config.filter,
        skip: config.skip,
        ..Options::default()
    };
    if std::env::var_os(BUILD).is_some() {
        build(&config.lexicons, &out, &options).unwrap();
    }
    check(&config.lexicons, &out, &options).unwrap();
}

/// The network, never asked: every lexicon pinned is a file here.
struct Pinned;

impl Source for Pinned {
    async fn resolve(&self, nsid: &str) -> Result<(String, serde_json::Value), String> {
        Err(format!("{nsid} is no file under lexicons/upstream"))
    }
}

/// Every lexicon file under `dir`.
fn files(dir: &Path) -> Vec<String> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            found.extend(files(&path));
        } else if path.extension().is_some_and(|e| e == "json") {
            found.push(path.display().to_string());
        }
    }
    found
}

#[tokio::test]
async fn the_manifest_pins_each_upstream_lexicon_as_it_is() {
    let upstream = root().join("lexicons/upstream");
    let rebuild = std::env::var_os(BUILD).is_some();
    let named = match rebuild {
        true => files(&upstream),
        false => Vec::new(),
    };
    let options = Install {
        manifest: root().join("lexicons.json"),
        lexicons: upstream,
        save: rebuild,
        update: false,
        ci: !rebuild,
    };
    install(&options, &named, &Pinned).await.unwrap();
}
