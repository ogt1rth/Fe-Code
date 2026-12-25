fn main() {
    #[cfg(feature = "native-onig")]
    {
        println!("cargo:rerun-if-changed=src/onig_shim.c");
        let mut config = pkg_config::Config::new();
        if cfg!(feature = "native-onig-static") { config.statik(true); }
        let onig = config
            .atleast_version("6.9.10")
            .probe("oniguruma")
            .expect("native-onig requires Oniguruma 6.9.10+ system library discoverable through pkg-config");
        if cfg!(feature = "native-onig-static") {
            let static_archive = onig.link_paths.iter().any(|dir|dir.join("libonig.a").is_file() || dir.join("onig.lib").is_file());
            assert!(static_archive, "native-onig-static requires a discoverable Oniguruma static archive (libonig.a/onig.lib)");
        }
        let mut build = cc::Build::new();
        build.file("src/onig_shim.c");
        for include in onig.include_paths {
            build.include(include);
        }
        build.compile("fe_textmate_onig");
    }
}
