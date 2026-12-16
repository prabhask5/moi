//! `scripts/check-personal.py` (ARCHITECTURE.md § Testing): no word of the list in the CI secret
//! `PERSONAL_DENYLIST` is in a file or a path of the tree. The lists here are invented; the real one is never
//! written into the repository.
#![allow(clippy::unwrap_used)]

use crate::common;

use std::path::Path;
use std::process::Command;

/// A git repository in a scratch directory holding `files`, and what the check says about it with `list`.
fn check(test: &str, files: &[(&str, &str)], list: Option<&str>) -> (i32, String) {
    let dir = common::scratch(test);
    let git = |args: &[&str]| {
        let out = Command::new("git").args(args).current_dir(&dir).output().unwrap();
        assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    };
    git(&["init", "-q"]);
    for (path, text) in files {
        let path = dir.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    git(&["add", "-A"]);
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("scripts/check-personal.py");
    let mut command = Command::new("python3");
    command.arg(script).current_dir(&dir).env_remove("PERSONAL_DENYLIST");
    if let Some(list) = list {
        command.env("PERSONAL_DENYLIST", list);
    }
    let out = command.output().unwrap();
    (
        out.status.code().unwrap(),
        String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr),
    )
}

const TREE: &[(&str, &str)] = &[
    (
        "README.md",
        "moi\n\ncurl -fsSL https://get.jdoe.example/moi/install.sh | sh\nSee github.com/jdoe7/moi and [jdoe7/standards](x).\n",
    ),
    ("LICENSE", "Copyright (c) J. Doe, jdoe\n"),
    ("Cargo.toml", "name = \"sampler\"\nrepository = \"https://github.com/jdoe7/moi\"\n"),
    ("src/lib.rs", "//! # sampler — the library behind the binary\nuse sampler::host;\n"),
    ("tests/a.rs", "use sampler::host::Host;\nfn f() { sampler::run() }\n"),
];

#[test]
fn without_the_list_the_check_says_so_and_passes() {
    let files = [TREE, &[("notes.txt", "the server of jdoe\n")]].concat();
    for list in [None, Some(""), Some(" \n,")] {
        let (code, out) = check("personal-no-list", &files, list);
        assert_eq!(code, 0, "{out}");
        assert_eq!(
            out,
            "PERSONAL_DENYLIST is not set: names of a real person or server are not looked for in this run\n"
        );
    }
}

#[test]
fn where_moi_comes_from_is_not_a_finding() {
    let (code, out) = check("personal-own", TREE, Some("jdoe, sampler\n203.0.113.77"));
    assert_eq!((code, out.as_str()), (0, ""));
}

#[test]
fn a_word_of_the_list_in_a_file_or_a_path_fails_without_being_printed() {
    let files = [
        TREE,
        &[
            ("tests/fixtures/hosts/one/root/etc/passwd", "root:x:0:0\nJDoe:x:1000:1000:J:/home/JDoe:/bin/bash\n"),
            ("tests/fixtures/hosts/one/root/home/jdoe/.profile", "export EDITOR=vi\n"),
            ("tests/fixtures/hosts/one/net", "dns nas.home 203.0.113.77\ndns other.home 203.0.113.7\n"),
            (
                "docs/development.md",
                "one\ncargo install sampler\nthe server sampler runs github.com/jdoe7/moi beside jdoe's own app\n",
            ),
            ("tests/fixtures/blob.db", "SQLite format 3\u{0}\u{1}\u{2}name\u{0}jdoe-app\u{0}"),
        ],
    ]
    .concat();
    let (code, out) = check("personal-found", &files, Some("jdoe,sampler\n203.0.113.77\n"));
    assert_eq!(code, 1, "{out}");
    assert_eq!(
        out,
        "✗ a word of PERSONAL_DENYLIST is in the tree (use an invented name; the word itself is not printed):\n\
         docs/development.md:3\n\
         tests/fixtures/blob.db:1\n\
         tests/fixtures/hosts/one/net:1\n\
         tests/fixtures/hosts/one/root/etc/passwd:2\n\
         tests/fixtures/hosts/one/root/home/jdoe/.profile (its path)\n"
    );
}
