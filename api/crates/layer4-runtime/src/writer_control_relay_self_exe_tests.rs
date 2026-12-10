use super::*;

fn supervisor_argv(path: &[u8]) -> Vec<u8> {
    [path, b"\0--serve\0"].concat()
}

#[test]
fn guest_self_exe_selects_both_translator_conventions_from_supervisor_argv() {
    let fixture = Fixture::new();
    let guest = fixture.root.join("supervisor");
    std::fs::write(&guest, b"guest").unwrap();
    let guest_id = FileIdentity::of(&std::fs::metadata(&guest).unwrap());
    let guest_path = guest.to_str().unwrap();
    let translator = fixture.translator_path.to_str().unwrap();
    let low_segment = line(
        BASE - 0x27000,
        "r--p",
        fixture.translator.identity,
        translator,
    );
    let guest_mapping = line(0x420000, "r-xp", guest_id, guest_path);
    let loader = "/lib/ld-fixture";
    let loader_base = 0x7f0000400000;
    let maps = [
        guest_mapping.clone(),
        line(loader_base, "r--p", library(30), loader),
        line(loader_base + 0x1000, "r-xp", library(30), loader),
        low_segment.clone(),
        line(BASE, "r-xp", fixture.translator.identity, translator),
        unbacked(CACHE, "rwxp", ""),
    ]
    .concat();
    let host = ProcBackedHost::new(&fixture, &maps);
    let exe = host.proc_self.join("exe");
    std::fs::remove_file(&exe).unwrap();
    std::os::unix::fs::symlink(&guest, &exe).unwrap();
    let auxv: Vec<u8> = [7usize, loader_base as usize, 0, 0]
        .into_iter()
        .flat_map(usize::to_ne_bytes)
        .collect();
    std::fs::write(host.proc_self.join("auxv"), auxv).unwrap();
    let cmdline = host.proc_self.join("cmdline");
    let guest_argv = supervisor_argv(guest.as_os_str().as_bytes());
    std::fs::write(&cmdline, &guest_argv).unwrap();

    let unprefixed = ocf_relay(&fixture, &fixture.guest_maps());
    let prefixed = fixture.translated_relay(&fixture.guest_maps());
    assert_eq!(inspect(&unprefixed, &host), Ok(true));
    assert_eq!(inspect(&prefixed, &host), Ok(false));
    let mut authority = fixture.translator.clone();
    authority.base = BASE - 0x27000;
    authority.mode = TranslatorMode::PreservesArgv0;
    assert_eq!(
        translator_from_proc(&host.proc_self),
        Ok(Some(authority.clone()))
    );

    std::fs::write(&cmdline, supervisor_argv(&fixture.translator.path)).unwrap();
    authority.mode = TranslatorMode::Prefixed;
    assert_eq!(translator_from_proc(&host.proc_self), Ok(Some(authority)));
    assert_eq!(inspect(&prefixed, &host), Ok(true));
    assert_eq!(inspect(&unprefixed, &host), Ok(false));

    for invalid in [
        Vec::new(),
        b"\0".to_vec(),
        b"/other/supervisor\0".to_vec(),
        [b"/other/supervisor\0".as_slice(), &guest_argv].concat(),
        guest.as_os_str().as_bytes().to_vec(),
    ] {
        std::fs::write(&cmdline, invalid).unwrap();
        assert_eq!(translator_from_proc(&host.proc_self), Ok(None));
        assert_eq!(inspect(&unprefixed, &host), Ok(false));
        assert_eq!(inspect(&prefixed, &host), Ok(false));
    }
    std::fs::remove_file(&cmdline).unwrap();
    for result in [
        translator_from_proc(&host.proc_self).map(|_| ()),
        inspect(&unprefixed, &host).map(|_| ()),
        inspect(&prefixed, &host).map(|_| ()),
    ] {
        assert!(matches!(
            result,
            Err(error) if error.starts_with("inspect supervisor command line:")
        ));
    }

    std::fs::write(cmdline, guest_argv).unwrap();
    for invalid_maps in [
        maps.replace(
            &guest_mapping,
            &line(0x420000, "r-xp", guest_id, "/other/guest"),
        ),
        maps.replace(
            &low_segment,
            &line(0x300000, "r--p", fixture.translator.identity, translator),
        ),
    ] {
        std::fs::write(host.proc_self.join("maps"), invalid_maps).unwrap();
        assert_eq!(translator_from_proc(&host.proc_self), Ok(None));
        assert_eq!(inspect(&unprefixed, &host), Ok(false));
    }
}
