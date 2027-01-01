use std::{collections::BTreeSet, env, fs, path::PathBuf};

fn providers(manifest: &str) -> Result<(BTreeSet<&str>, Option<&str>), &'static str> {
    let mut names = BTreeSet::new();
    let mut triage = None;
    for line in manifest.lines().map(str::trim) {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut fields = line.split_whitespace();
        let (Some(contract), Some(name), None) = (fields.next(), fields.next(), fields.next())
        else {
            return Err("expected flags_v1 or triage_v1 and ext_<id>");
        };
        let id = name.strip_prefix("ext_").ok_or("missing ext_ prefix")?;
        if !matches!(id.as_bytes().first(), Some(b'a'..=b'z'))
            || id.len() > 12
            || !id
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
        {
            return Err("invalid provider id");
        }
        if names.contains(name) || triage == Some(name) {
            return Err("duplicate program");
        }
        match contract {
            "flags_v1" if names.len() < 8 => {
                names.insert(name);
            }
            "triage_v1" if triage.is_none() => triage = Some(name),
            _ => return Err("unknown contract or provider limit exceeded"),
        }
    }
    Ok((names, triage))
}

fn main() {
    println!("cargo:rerun-if-changed=src/linker.ld");
    println!("cargo:rerun-if-changed=team-providers.txt");
    let manifest = fs::read_to_string("team-providers.txt").unwrap();
    let (names, triage) = providers(&manifest).expect("invalid team-providers.txt");
    for name in names.iter().chain(triage.iter()) {
        let source = format!("src/bin/{name}.rs");
        println!("cargo:rerun-if-changed={source}");
        assert!(std::path::Path::new(&source).is_file(), "missing {source}");
    }
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let program = triage.unwrap_or_default();
    fs::write(out.join("triage_v1.rs"), format!("{program:?}")).unwrap();
    let names: Vec<_> = names.into_iter().collect();
    fs::write(out.join("flags_v1.rs"), format!("&{names:?}")).unwrap();
}

#[test]
fn manifest_is_bounded_and_unambiguous() {
    assert_eq!(
        providers("# ok\nflags_v1 ext_b\nflags_v1 ext_a")
            .unwrap()
            .0
            .into_iter()
            .collect::<Vec<_>>(),
        ["ext_a", "ext_b"]
    );
    assert_eq!(providers("triage_v1 ext_rank").unwrap().1, Some("ext_rank"));
    for invalid in [
        "triage_v1 ext_a\ntriage_v1 ext_b",
        "triage_v1 ext_a\nflags_v1 ext_a",
        "unknown ext_a",
        "flags_v1 team_writer",
        "flags_v1 ext_../x",
        "flags_v1 ext_1",
        "flags_v1 ext_x ext_y",
        "flags_v1 ext_abcdefghijklz",
        "flags_v1 ext_a\nflags_v1 ext_a",
    ] {
        assert!(providers(invalid).is_err());
    }
    let many = (0..9)
        .map(|i| format!("flags_v1 ext_x{i}\n"))
        .collect::<String>();
    assert!(providers(&many).is_err());
}
