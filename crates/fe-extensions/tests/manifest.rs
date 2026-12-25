use fe_extensions::*;
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::path::PathBuf;

fn package(name: &str) -> Value {
    json!({"publisher":"Example","name":name,"version":"1.2.3","engines":{"vscode":"^1.152.0"}})
}
fn parse(v: &Value) -> std::io::Result<Manifest> {
    parse_manifest(&serde_json::to_vec(v).unwrap())
}
fn manifest_in(dir: &std::path::Path, name: &str, m: &Value) -> PathBuf {
    let child = dir.join(name);
    std::fs::create_dir(&child).unwrap();
    let path = child.join("package.json");
    std::fs::write(&path, serde_json::to_vec(m).unwrap()).unwrap();
    path
}
#[test]
fn basic_required_fields_and_inert_entries() {
    let mut v = package("Test");
    v["main"] = json!("../../could-be-script.js");
    v["browser"] = json!("https://unread.invalid/index.js");
    v["scripts"] = json!({"postinstall":"do-not-run"});
    v["activationEvents"] = json!(["*"]);
    v["extensionDependencies"] = json!(["another.package"]);
    let m = parse(&v).unwrap();
    assert_eq!(m.id, "example.test");
    assert!(m.declares_executable_extension() && m.declares_scripts);
    assert_eq!(m.activation_events, ["*"]);
    assert_eq!(m.dependencies, ["another.package"]);
    for key in ["name", "version", "engines"] {
        let mut bad = v.clone();
        bad.as_object_mut().unwrap().remove(key);
        assert!(parse(&bad).is_err(), "{key}");
    }
    v["version"] = json!("not-a-semver");
    assert!(parse(&v).is_err());
}

#[test]
fn omitted_publisher_and_declarative_engine_are_metadata() {
    let v = json!({"name":"declarative","version":"1.0.0-beta.1","engines":{"vscode":"*"}});
    let m = parse(&v).unwrap();
    assert_eq!(m.id, "undefined_publisher.declarative");
    assert_eq!(m.vscode_engine, "*");
    assert!(!m.declares_executable_extension());
}

#[test]
fn code_oss_points_and_platform_key_fallback() {
    let mut v = package("all");
    v["contributes"] = json!({
        "themes":[{"label":"No asset load","uiTheme":"vs-dark","path":"./theme.json"}],
        "languages":[{"id":"fe","aliases":["Ferrous"],"extensions":[".fe"],"filenames":["FeBuild"],"filenamePatterns":["*.ferrous"],"firstLine":"^#!fe","mimetypes":["text/x-fe"],"configuration":"./language/config.json","icon":{"light":"./light.svg","dark":"./dark.svg"}}],
        "keybindings":{"command":"ext.inert","key":"ctrl+k ctrl+t","mac":"cmd+k cmd+t","linux":"","args":{"never":"execute"},"when":"editorTextFocus"},
        "snippets":[{"language":"fe","path":"./snippets/fe.json"},{"path":"./all.code-snippets"}],
        "commands":[{"command":"ext.inert","title":"Not wired"}],
        "grammars":[{"language":"fe","scopeName":"source.fe","path":"./not-read.json"}],
    });
    let m = parse(&v).unwrap();
    assert!(m.issues.is_empty());
    assert_eq!(m.themes[0].base, BaseTheme::VsDark);
    assert_eq!(m.themes[0].path, "theme.json");
    assert_eq!(m.languages[0].filename_patterns, ["*.ferrous"]);
    assert_eq!(
        m.languages[0].configuration.as_deref(),
        Some("language/config.json")
    );
    assert_eq!(m.keybindings[0].key_for(Platform::Mac), Some("cmd+k cmd+t"));
    assert_eq!(
        m.keybindings[0].key_for(Platform::Windows),
        Some("ctrl+k ctrl+t")
    );
    assert_eq!(m.keybindings[0].key_for(Platform::Linux), None);
    assert!(m.keybindings[0].has_args);
    assert_eq!(m.snippets[1].language, None);
    assert_eq!(m.unsupported_points, ["commands", "grammars"]);
}

#[test]
fn invalid_entries_skip_without_hiding_valid_siblings() {
    let mut v = package("valid");
    v["contributes"] = json!({
        "themes":[{"path":"./a","uiTheme":"hc-light"},{"path":"./b","uiTheme":"unknown"},{"path":"../../escape","uiTheme":"vs"}],
        "languages":[{"id":"fine"},{"id":"invalid","extensions":"not-an-array"}],
        "keybindings":[{"command":"only.mac","mac":"cmd+x"},{"key":"a"},{"command":"bad","when":true}],
        "snippets":[{"language":"fine","path":"./a.json"},{"path":"./global.json"},{"path":"./global.code-snippets"}]
    });
    let m = parse(&v).unwrap();
    assert_eq!(
        (
            m.themes.len(),
            m.languages.len(),
            m.keybindings.len(),
            m.snippets.len()
        ),
        (1, 1, 1, 2)
    );
    assert_eq!(m.issues.len(), 6);
    assert!(m.issues.iter().any(|x| x.field == "contributes.themes[2]"));
}

#[test]
fn relative_path_security_is_portable_and_not_an_asset_loader() {
    for candidate in [
        "../secret",
        "sub/../secret",
        "/etc/passwd",
        "C:/root",
        "C:\\root",
        "\\\\server\\share",
        "file://outside",
        "%2e%2e/secret",
        "a//b",
        "./",
        "a/.",
        "a/ ",
        "a/b\u{0000}",
    ] {
        let mut v = package("paths");
        v["contributes"] = json!({"themes":[{"path":candidate,"uiTheme":"vs"}]});
        let m = parse(&v).unwrap();
        assert!(m.themes.is_empty(), "{candidate:?}");
        assert_eq!(m.issues.len(), 1);
    }
}

#[test]
fn oversized_and_wrong_shape_reject_manifest() {
    assert!(parse_manifest(&vec![b' '; MAX_MANIFEST_BYTES + 1]).is_err());
    let mut v = package("many");
    v["contributes"] = json!({"themes":vec![Value::Null;MAX_CONTRIBUTIONS+1]});
    assert!(parse(&v).is_err());
    v["contributes"] = json!([]);
    assert!(parse(&v).is_err());
    assert!(parse_manifest(b"{ /* not strict JSON */ }").is_err());
    let nested = format!("{}0{}", "[".repeat(200), "]".repeat(200));
    assert!(parse_manifest(nested.as_bytes()).is_err());
}

#[cfg(any(target_vendor = "apple", target_os = "linux", target_os = "android"))]
#[test]
fn explicit_inventory_and_no_asset_reads() {
    let tmp = tempfile::tempdir().unwrap();
    // macOS's /var is a symlink; selected canonical paths are required.
    let root = tmp.path().canonicalize().unwrap();
    let mut a = package("one");
    a["contributes"] = json!({
        "languages":[{"id":"new"}],
        "themes":[{"path":"absent/theme.json","uiTheme":"vs"}],
        "snippets":[{"language":"new","path":"absent/a.json"},{"language":"external","path":"missing.json"}]
    });
    let first = manifest_in(&root, "one", &a);
    let mut b = package("two");
    b["main"] = json!("absent.js");
    b["contributes"] =
        json!({"snippets":[{"language":"other","path":"no.json"},{"path":"all.code-snippets"}]});
    let second = manifest_in(&root, "two", &b);
    // Malformed unrelated sibling must never be scanned.
    let bad = root.join("unselected");
    std::fs::create_dir(&bad).unwrap();
    std::fs::write(bad.join("package.json"), b"bad-json").unwrap();
    let r = Registry::load(&[first, second]).unwrap();
    assert_eq!(r.packages().count(), 2);
    assert_eq!(r.get("EXAMPLE.ONE").unwrap().manifest.themes.len(), 1);
    assert_eq!(r.themes().count(), 1);
    assert_eq!(r.languages().count(), 1);
    assert_eq!(r.snippets().count(), 4);
    let unresolved = r.unresolved_snippet_languages(&BTreeSet::from(["external".into()]));
    assert_eq!(unresolved.len(), 1);
    assert_eq!(unresolved[0].1.language.as_deref(), Some("other"));
}
#[cfg(any(target_vendor = "apple", target_os = "linux", target_os = "android"))]
#[test]
fn reject_duplicate_identity_and_symlink_components() {
    use std::os::unix::fs::symlink;
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let first = manifest_in(&root, "one", &package("Alpha"));
    let second = manifest_in(&root, "two", &package("alpha"));
    assert!(Registry::load(&[first.clone(), second]).is_err());
    let linkdir = root.join("linkdir");
    symlink(first.parent().unwrap(), &linkdir).unwrap();
    assert!(Registry::load(&[linkdir.join("package.json")]).is_err());
    let leaf = root.join("leaf");
    std::fs::create_dir(&leaf).unwrap();
    symlink(&first, leaf.join("package.json")).unwrap();
    assert!(Registry::load(&[leaf.join("package.json")]).is_err());
    assert!(Registry::load(&[root.join("one/../one/package.json")]).is_err());
    assert!(Registry::load(&[PathBuf::from("package.json")]).is_err());
    assert!(Registry::load(&[first.parent().unwrap().to_owned()]).is_err());
    assert!(Registry::load(&vec![first; MAX_PACKAGES + 1]).is_err());
}
#[cfg(any(target_vendor = "apple", target_os = "linux", target_os = "android"))]
#[test]
fn refuses_large_non_regular_and_aggregate_over_budget() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let bad = root.join("directory");
    std::fs::create_dir(&bad).unwrap();
    std::fs::create_dir(bad.join("package.json")).unwrap();
    assert!(Registry::load(&[bad.join("package.json")]).is_err());
    let big = root.join("big");
    std::fs::create_dir(&big).unwrap();
    std::fs::write(big.join("package.json"), vec![0; MAX_MANIFEST_BYTES + 1]).unwrap();
    assert!(Registry::load(&[big.join("package.json")]).is_err());
    let mut paths = vec![];
    // Padding is ignored by parser; aggregate cap covers even unknown fields.
    for i in 0..(MAX_INVENTORY_BYTES / MAX_MANIFEST_BYTES + 1) {
        let mut v = package(&format!("name-{i}"));
        v["unknownPadding"] = json!("x".repeat(MAX_MANIFEST_BYTES - 256));
        paths.push(manifest_in(&root, &format!("part-{i}"), &v));
    }
    assert!(Registry::load(&paths).is_err());
}

#[cfg(any(target_vendor = "apple", target_os = "linux", target_os = "android"))]
#[test]
fn only_the_chosen_declared_snippet_can_be_opened() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let mut v = package("Imports");
    v["main"] = json!("./never-executed.js");
    v["contributes"] = json!({"snippets":[{"language":"rust","path":"./data/rs.json"},{"path":"global.code-snippets"},{"language":"rust","path":"never-executed.js"}]});
    let manifest = manifest_in(&root, "origin", &v);
    let registry = Registry::load(std::slice::from_ref(&manifest)).unwrap();
    // Constructing the capability doesn't read anything.
    let source = registry.snippet_source("EXAMPLE.IMPORTS", 0).unwrap();
    assert_eq!(source.language(), Some("rust"));
    assert!(registry.snippet_source("missing", 0).is_none());
    assert!(registry.snippet_source("example.imports", 9).is_none());
    assert!(source.read_text().is_err());
    let origin = manifest.parent().unwrap();
    std::fs::create_dir(origin.join("data")).unwrap();
    let expected = origin.join("data/rs.json");
    assert_eq!(source.display_path(), expected);
    std::fs::write(&expected, r#"{"hello":{"body":"hello"}}"#).unwrap();
    assert_eq!(source.read_text().unwrap(), r#"{"hello":{"body":"hello"}}"#);
    let global = registry.snippet_source("example.imports", 1).unwrap();
    assert_eq!(global.language(), None);
    std::fs::write(origin.join("never-executed.js"), "{}").unwrap();
    assert!(registry.snippet_source("example.imports", 2).unwrap().read_text().is_err());
}

#[cfg(any(target_vendor = "apple", target_os = "linux", target_os = "android"))]
#[test]
fn catalog_reads_reject_oversize_invalid_utf8_directory_and_links() {
    use std::os::unix::fs::symlink;
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let mut v = package("secure");
    v["contributes"] = json!({"snippets":[{"path":"data/all.code-snippets"}]});
    let manifest = manifest_in(&root, "original", &v);
    let source = Registry::load(&[manifest]).unwrap().snippet_source("example.secure", 0).unwrap();
    let data = root.join("original/data");
    std::fs::create_dir(&data).unwrap();
    let file = data.join("all.code-snippets");
    std::fs::write(&file, vec![b' '; MAX_SNIPPET_BYTES+1]).unwrap();
    assert!(source.read_text().is_err());
    std::fs::write(&file, [255u8]).unwrap();
    assert!(source.read_text().is_err());
    std::fs::remove_file(&file).unwrap();
    std::fs::create_dir(&file).unwrap();
    assert!(source.read_text().is_err());
    std::fs::remove_dir(&file).unwrap();
    let outside = root.join("elsewhere");
    std::fs::create_dir(&outside).unwrap();
    std::fs::write(outside.join("all.code-snippets"), "{}").unwrap();
    symlink(outside.join("all.code-snippets"), &file).unwrap();
    assert!(source.read_text().is_err());
    std::fs::remove_file(&file).unwrap();
    std::fs::remove_dir(&data).unwrap();
    symlink(&outside, data).unwrap();
    assert!(source.read_text().is_err());
    // Even a regular replacement directory at the same displayed name cannot
    // become the previously inspected package.
    std::fs::rename(root.join("original"), root.join("old")).unwrap();
    std::fs::create_dir_all(root.join("original/data")).unwrap();
    std::fs::write(root.join("original/data/all.code-snippets"), "{}").unwrap();
    assert!(source.read_text().is_err());
}

#[cfg(any(target_vendor = "apple", target_os = "linux", target_os = "android"))]
#[test]
fn separately_selected_theme_resolves_held_nested_includes_without_loading_other_assets() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let mut v = package("Colors");
    v["main"] = json!("never-run.js");
    v["contributes"] = json!({"themes":[
        {"id":"copied-title","label":"Local Light","path":"themes/child.json","uiTheme":"vs"},
        {"label":"Absent sibling","path":"themes/absent.json","uiTheme":"vs-dark"}
    ]});
    let manifest = manifest_in(&root, "theme", &v);
    let registry = Registry::load(std::slice::from_ref(&manifest)).unwrap();
    assert_eq!(registry.themes().count(), 2);
    assert!(registry.theme_source("missing",0).is_none());
    assert!(registry.theme_source("example.colors",7).is_none());
    let source = registry.theme_source("EXAMPLE.COLORS",0).unwrap();
    assert_eq!(source.package_id(),"example.colors");
    assert_eq!(source.label(),"Local Light");
    assert!(source.resolve().is_err()); // inspection didn't require files to exist
    let folder = manifest.parent().unwrap().join("themes");
    std::fs::create_dir_all(folder.join("sub")).unwrap();
    let child = folder.join("child.json");
    assert_eq!(source.display_path(), child);
    std::fs::write(folder.join("sub/base.json"), r##"{"colors":{"editor.foreground":"#123456"},"tokenColors":[{"scope":"keyword","settings":{"foreground":"#abcdef"}}]}"##).unwrap();
    std::fs::write(&child,r##"{"include":"sub/base.json","name":"Untrusted File Name","colors":{"editor.background":"#f0f0f0"},"tokenColors":[{"scope":"keyword","settings":{"foreground":"#112233"}}]}"##).unwrap();
    let loaded=source.resolve().unwrap();
    assert_eq!(loaded.id,"example.colors:themes/child.json");
    assert_eq!(loaded.label,"Local Light");
    assert_eq!(loaded.kind,fe_theme::Kind::Light);
    assert_eq!(loaded.sources,["themes/sub/base.json","themes/child.json"]);
    assert_eq!(loaded.editor_background(),fe_theme::Color::from_hex("#f0f0f0").unwrap());
    assert_eq!(loaded.editor_foreground(),fe_theme::Color::from_hex("#123456").unwrap());
    assert_eq!(loaded.resolve_scope(&["keyword"]).foreground,fe_theme::Color::from_hex("#112233"));
    assert!(!folder.join("absent.json").exists());
    // Same source ID, independent content snapshots. The first resolved
    // theme's data must never follow subsequent source edits automatically.
    std::fs::write(&child,r##"{"colors":{"editor.background":"#abcdef"}}"##).unwrap();
    let changed=source.resolve().unwrap();
    assert_eq!(loaded.id,changed.id);
    assert_ne!(loaded.editor_background(),changed.editor_background());
    assert_eq!(loaded.editor_background(),fe_theme::Color::from_hex("#f0f0f0").unwrap());
}

#[cfg(any(target_vendor = "apple", target_os = "linux", target_os = "android"))]
#[test]
fn theme_source_rejects_escaping_paths_links_invalid_data_and_replaced_package() {
    use std::os::unix::fs::symlink;
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().canonicalize().unwrap();
    let mut v=package("Safe");
    v["contributes"]=json!({"themes":[{"path":"theme.json","uiTheme":"hc-black"}]});
    let manifest=manifest_in(&root,"package",&v);
    let source=Registry::load(&[manifest]).unwrap().theme_source("example.safe",0).unwrap();
    let folder=root.join("package");
    let file=folder.join("theme.json");
    let external=root.join("outside.json");
    std::fs::write(&external,"{}").unwrap();
    for bad in ["../outside.json","https://host.invalid/theme.json","%2e%2e/outside.json","folder /base.json"] {
        std::fs::write(&file,serde_json::json!({"include":bad}).to_string()).unwrap();
        assert!(source.resolve().is_err(),"{bad}");
    }
    std::fs::write(&file,r#"{"include":"theme.json"}"#).unwrap();
    assert!(source.resolve().is_err());
    std::fs::write(&file,r#"{"tokenColors":"external.tmTheme"}"#).unwrap();
    assert!(source.resolve().is_err());
    std::fs::write(&file,[255u8]).unwrap();
    assert!(source.resolve().is_err());
    std::fs::write(&file,vec![b' ';MAX_THEME_FILE_BYTES+1]).unwrap();
    assert!(source.resolve().is_err());
    std::fs::write(&file,r#"{"include":"base.json"}"#).unwrap();
    symlink(&external,folder.join("base.json")).unwrap();
    assert!(source.resolve().is_err());
    std::fs::write(&file,r#"{"include":"link/base.json"}"#).unwrap();
    std::fs::create_dir(root.join("outside")).unwrap();
    std::fs::write(root.join("outside/base.json"),"{}").unwrap();
    symlink(root.join("outside"),folder.join("link")).unwrap();
    assert!(source.resolve().is_err());
    std::fs::remove_file(&file).unwrap();
    symlink(&external,&file).unwrap();
    assert!(source.resolve().is_err());
    std::fs::rename(&folder,root.join("held")).unwrap();
    std::fs::create_dir(&folder).unwrap();
    std::fs::write(&file,"{}").unwrap();
    assert!(source.resolve().is_err());
}
