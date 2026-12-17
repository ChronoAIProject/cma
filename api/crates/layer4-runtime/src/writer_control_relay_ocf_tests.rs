use super::*;
use crate::writer_process::{verify_absence_since, ProcessRecord};
use std::collections::{BTreeMap, BTreeSet};

fn ocf_translator(fixture: &Fixture) -> Translator {
    let mut translator = fixture.translator.clone();
    translator.mode = TranslatorMode::PreservesArgv0;
    translator
}

fn ocf_relay(fixture: &Fixture, maps: &str) -> PathBuf {
    fixture.process(&fixture.translator_path, &relay(), maps)
}

fn check_ocf(fixture: &Fixture, process: &Path) -> Result<bool, String> {
    inspect(process, &host(Some(ocf_translator(fixture))))
}

#[test]
fn ocf_supervisor_discovery_and_proc_view() {
    let fixture = Fixture::new();
    let guest = library(1);
    let guest_path = "/usr/local/bin/layer4-runtime";
    let loader_base_addr = 0x7f0000400000;
    let loader = "/usr/lib/x86_64-linux-gnu/ld-linux-x86-64.so.2";
    let translator_path = "/opt/binfmt/ocf-translator";
    let translator_id = FileIdentity {
        device: (0, 0x25),
        inode: 2,
    };
    let own = Image {
        path: translator_path.as_bytes(),
        identity: translator_id,
    };
    let guest_exe = line(0x420000, "r-xp", guest, guest_path);
    let translator_exe = line(BASE, "r-xp", translator_id, translator_path);
    let translator_header = line(BASE - 0x27000, "r--p", translator_id, translator_path);
    let maps = [
        line(0x400000, "r--p", guest, guest_path),
        guest_exe.clone(),
        line(0x7f0000000000, "r-xp", library(11), LIBC),
        line(loader_base_addr, "r--p", library(30), loader),
        line(loader_base_addr + 0x1000, "r-xp", library(30), loader),
        unbacked((0x7f0000600000, 0x7f0000601000), "r-xp", ""),
        translator_header.clone(),
        translator_exe.clone(),
        unbacked((BASE + 0x1000, BASE + 0x2000), "rw-p", ""),
        unbacked(CACHE, "rwxp", ""),
        unbacked((0xffffb7ff0000, 0xffffb7ff1000), "r-xp", "[vdso]"),
    ]
    .concat();
    let expected_translator = Translator {
        path: translator_path.as_bytes().to_vec(),
        identity: translator_id,
        base: BASE - 0x27000,
        code_caches: vec![CACHE],
        mode: TranslatorMode::PreservesArgv0,
    };
    assert_eq!(
        binfmt_translator(maps.as_bytes(), own, Some(loader_base_addr), None),
        Ok(Some(expected_translator.clone()))
    );
    // Even if AT_BASE points at the translator base, own still resolves as OCF.
    assert_eq!(
        binfmt_translator(maps.as_bytes(), own, Some(BASE - 0x27000), None),
        Ok(Some(expected_translator))
    );

    // Direct `/proc/self` reading follows `exe` symlink for path and metadata.
    let proc_self = fixture.root.join("proc-self-ocf");
    std::fs::create_dir(&proc_self).unwrap();
    std::os::unix::fs::symlink(&fixture.translator_path, proc_self.join("exe")).unwrap();
    let fixture_translator_str = String::from_utf8(fixture.translator.path.clone()).unwrap();
    let proc_maps = [
        guest_exe.clone(),
        line(0x7f0000000000, "r-xp", library(11), LIBC),
        line(
            BASE,
            "r-xp",
            fixture.translator.identity,
            &fixture_translator_str,
        ),
        unbacked(CACHE, "rwxp", ""),
    ]
    .concat();
    std::fs::write(proc_self.join("maps"), proc_maps).unwrap();
    let auxv = proc_self.join("auxv");
    let terminator = [0; 2 * std::mem::size_of::<usize>()];
    std::fs::write(&auxv, terminator).unwrap();
    std::fs::write(proc_self.join("cmdline"), b"/opt/binfmt/translator\0").unwrap();
    assert_eq!(
        translator_from_proc(&proc_self),
        Ok(Some(ocf_translator(&fixture)))
    );

    for malformed in [b"".as_slice(), b"\0"] {
        std::fs::write(&auxv, malformed).unwrap();
        assert_eq!(
            translator_from_proc(&proc_self),
            Err("malformed supervisor auxiliary vector".into())
        );
    }
    std::fs::write(&auxv, terminator).unwrap();
    assert_eq!(
        translator_from_proc(&proc_self),
        Ok(Some(ocf_translator(&fixture)))
    );

    // Reject shared-object `/proc/self/exe` (e.g. direct ld.so invocation).
    let ld_own = Image {
        path: loader.as_bytes(),
        identity: library(30),
    };
    let native_maps = [
        guest_exe.clone(),
        line(loader_base_addr, "r-xp", library(30), loader),
    ]
    .concat();
    assert_eq!(
        binfmt_translator(native_maps.as_bytes(), ld_own, Some(loader_base_addr), None),
        Ok(None)
    );

    // Reject missing own mapping, ambiguous third program, writable/deleted/memfd
    // mappings, and a translator mapped at or below the guest program.
    let guest_deleted = line(0x420000, "r-xp", guest, &format!("{guest_path} (deleted)"));
    let guest_writable = line(0x420000, "rwxp", guest, guest_path);
    let translator_writable = line(BASE, "rwxp", translator_id, translator_path);
    let early_header = line(0x300000, "r--p", translator_id, translator_path);
    for bad in [
        maps.replace(&translator_exe, ""),
        maps.clone() + &line(0x900000000000, "r-xp", library(3), "/opt/binfmt/other"),
        maps.replace(&translator_exe, &translator_writable),
        maps.replace(&guest_exe, &guest_writable),
        maps.replace(&guest_exe, &guest_deleted),
        maps.replace(&translator_header, &early_header),
    ] {
        assert_eq!(
            binfmt_translator(bad.as_bytes(), own, Some(loader_base_addr), None),
            Ok(None),
            "maps:\n{bad}"
        );
    }
    for path in ["/opt/binfmt/ocf-translator (deleted)", "/memfd:translator"] {
        let own = image(path, translator_id);
        assert_eq!(
            binfmt_translator(maps.as_bytes(), own, None, None),
            Ok(None)
        );
    }
}

#[test]
fn ocf_discovery_recovers_split_supervisor_executable_identity() {
    let fixture = Fixture::new();
    let guest = "/usr/local/bin/layer4-runtime";
    let translator_path = std::str::from_utf8(&fixture.translator.path).unwrap();
    let translator_id = fixture.translator.identity;
    let header = BASE - 0x27000;
    let loader = 0x7f0000400000;
    let segment = |perms, path| line(BASE, perms, translator_id, path);
    let executable = segment("r-xp", translator_path);
    let header_map = line(header, "r--p", translator_id, translator_path);
    let maps = [
        line(0x420000, "r-xp", library(1), guest),
        line(loader, "r-xp", library(30), "/usr/lib/ld-linux.so.2"),
        header_map.clone(),
        executable.clone(),
        unbacked(CACHE, "rwxp", ""),
    ]
    .concat();
    let split = image(guest, translator_id);
    let guest_argv = Some(guest.as_bytes());
    let discover =
        |maps: &str, own, argv0| binfmt_translator(maps.as_bytes(), own, Some(loader), argv0);
    let discovered = discover(&maps, split, guest_argv).unwrap();
    let mut expected = ocf_translator(&fixture);
    expected.base = header;
    assert_eq!(discovered, Some(expected));

    let discovered_host = host(discovered);
    let relay_maps = fixture.guest_maps();
    let relay = ocf_relay(&fixture, &relay_maps);
    let prefixed = fixture.translated_relay(&relay_maps);
    let altered = args(&["/usr/bin/python3", "-I", "-u", "-c", "pass"]);
    let altered = fixture.process(&fixture.translator_path, &altered, &relay_maps);
    let foreign_maps = line(0x200000, "r-xp", library(20), "/bin/bash") + &relay_maps;
    let foreign = ocf_relay(&fixture, &foreign_maps);
    assert_eq!(inspect(&relay, &discovered_host), Ok(true));
    for process in [prefixed, altered, foreign] {
        assert_eq!(inspect(&process, &discovered_host), Ok(false));
    }

    let wrong_argv = format!("/other-command\0{guest}\0");
    let argv0 = wrong_argv.as_bytes().split(|byte| *byte == 0).next();
    let (mut wrong_device, mut wrong_inode) = (translator_id, translator_id);
    wrong_device.device.1 ^= 1;
    wrong_inode.inode ^= 1;
    for (own, argv0) in [
        (split, None),
        (split, Some(translator_path.as_bytes())),
        (split, argv0),
        (image("/other-command", translator_id), guest_argv),
        (image(guest, wrong_device), guest_argv),
        (image(guest, wrong_inode), guest_argv),
    ] {
        assert_eq!(discover(&maps, own, argv0), Ok(None));
    }
    let deleted = format!("{translator_path} (deleted)");
    let early_header = line(0x400000, "r--p", translator_id, translator_path);
    for bad_maps in [
        maps.replace(&executable, ""),
        maps.clone() + &line(BASE + 0x2000, "r-xp", translator_id, translator_path),
        maps.clone() + &line(BASE + 0x2000, "r-xp", translator_id, "/usr/lib/alias.so"),
        maps.replace(&executable, &segment("rwxp", translator_path)),
        maps.replace(&executable, &segment("r-xp", &deleted)),
        maps.replace(&executable, &segment("r-xp", "/memfd:translator")),
        maps.replace(&executable, &segment("r-xp", "/usr/lib/translator.so")),
        maps.clone() + &line(BASE + 0x2000, "r-xp", library(40), "/opt/other"),
        maps.replace(&header_map, &early_header),
    ] {
        assert_eq!(
            discover(&bad_maps, split, guest_argv),
            Ok(None),
            "{bad_maps}"
        );
    }
    let same_path = segment("r-xp", guest);
    let coherent = maps.replace(&executable, &same_path);
    let mut expected = ocf_translator(&fixture);
    expected.path = guest.as_bytes().to_vec();
    assert_eq!(discover(&coherent, split, None), Ok(Some(expected)));
    assert_eq!(
        discover(&coherent.replace(&same_path, ""), split, None),
        Ok(None)
    );
    let parsed = maps::parse_maps(coherent.as_bytes()).unwrap();
    assert!(maps::split_executable_image(&parsed, &parsed[0], split, None, guest_argv).is_none());

    let with_translator_as_loader =
        binfmt_translator(maps.as_bytes(), split, Some(header), guest_argv);
    assert_eq!(with_translator_as_loader, Ok(None));
}

#[test]
fn ocf_translated_relay_requires_matching_translator_and_argv_convention() {
    let fixture = Fixture::new();
    let guest = fixture.guest_maps();
    let process = ocf_relay(&fixture, &guest);
    assert_eq!(check_ocf(&fixture, &process), Ok(true));

    // Also accepted when neither supervisor nor relay maps a code cache.
    let cache = unbacked(CACHE, "rwxp", "");
    let mut no_cache = ocf_translator(&fixture);
    no_cache.code_caches.clear();
    let without_cache = ocf_relay(&fixture, &guest.replace(&cache, ""));
    assert_eq!(inspect(&without_cache, &host(Some(no_cache))), Ok(true));

    // Native supervisor and prefixed-translator supervisor both reject OCF shape.
    assert_eq!(inspect(&process, &host(None)), Ok(false));
    assert_eq!(fixture.check(&process), Ok(false));

    // OCF supervisor rejects prefixed cmdline and altered/non-relay Python argv.
    let prefixed = fixture.translated_relay(&guest);
    assert_eq!(check_ocf(&fixture, &prefixed), Ok(false));
    let script = args(&["/usr/bin/python3", "-I", "-u", "-c", "print('not a relay')"]);
    let altered = fixture.process(&fixture.translator_path, &script, &guest);
    assert_eq!(check_ocf(&fixture, &altered), Ok(false));

    // Reject wrong translator path or wrong translator inode on `/proc/<pid>/exe`.
    let mut elsewhere = ocf_translator(&fixture);
    elsewhere.path = b"/other/translator".to_vec();
    assert_eq!(inspect(&process, &host(Some(elsewhere))), Ok(false));

    let other = fixture.root.join("other-translator");
    std::fs::write(&other, b"other").unwrap();
    let mut impostor = ocf_translator(&fixture);
    impostor.identity = FileIdentity::of(&std::fs::metadata(&other).unwrap());
    let wrong_inode_exe = ocf_relay(&fixture, &fixture.guest_maps_under(&impostor));
    assert_eq!(
        inspect(&wrong_inode_exe, &host(Some(impostor.clone()))),
        Ok(false)
    );
    let wrong_path_exe = fixture.process(&other, &relay(), &guest);
    assert_eq!(check_ocf(&fixture, &wrong_path_exe), Ok(false));

    // Reject when translator is absent or mismatched in `/proc/<pid>/maps`.
    let translator_line = line(
        BASE,
        "r-xp",
        fixture.translator.identity,
        &String::from_utf8(fixture.translator.path.clone()).unwrap(),
    );
    let missing_translator_map = ocf_relay(&fixture, &guest.replace(&translator_line, ""));
    assert_eq!(check_ocf(&fixture, &missing_translator_map), Ok(false));
    let wrong_translator_map = ocf_relay(&fixture, &fixture.guest_maps_under(&impostor));
    assert_eq!(check_ocf(&fixture, &wrong_translator_map), Ok(false));
}

#[test]
fn ocf_translated_relay_rejects_unaccounted_writable_deleted_and_memfd_mappings() {
    let fixture = Fixture::new();
    let python = expected().display().to_string();
    let guest = fixture.guest_maps();
    let cache = unbacked(CACHE, "rwxp", "");
    let translator_str = String::from_utf8(fixture.translator.path.clone()).unwrap();
    let deleted_lib = format!("{LIBC} (deleted)");
    let mut replaced = pinned();
    replaced.inode += 1;
    let moved = |range| guest.replace(&cache, &unbacked(range, "rwxp", ""));

    let rwx = MappedImage::parse(b"effff7ff8000-efffffff8000 rwxp 00000000 00:00 0").unwrap();
    assert!(rwx.executable() && rwx.writable() && rwx.anonymous());

    for maps in [
        String::new(),
        // Unknown program mapped lowest even with exact relay cmdline + OCF exe.
        line(0x200000, "r-xp", library(20), "/bin/bash") + &guest,
        // Missing, replaced, or deleted guest interpreter.
        guest.replace(&line(0x420000, "r-xp", pinned(), &python), ""),
        guest.replace(
            &line(0x420000, "r-xp", pinned(), &python),
            &line(0x420000, "r-xp", replaced, &python),
        ),
        guest.replace(&format!(" {python}\n"), &format!(" {python} (deleted)\n")),
        // Writable file-backed or kernel executable mappings (`rwxp`).
        guest.replace(
            &line(0x420000, "r-xp", pinned(), &python),
            &line(0x420000, "rwxp", pinned(), &python),
        ),
        guest.replace(
            &line(BASE, "r-xp", fixture.translator.identity, &translator_str),
            &line(BASE, "rwxp", fixture.translator.identity, &translator_str),
        ),
        guest.replace(
            &line(0x7f0000000000, "r-xp", library(11), LIBC),
            &line(0x7f0000000000, "rwxp", library(11), LIBC),
        ),
        guest.replace(
            &unbacked((0xffffb7ff0000, 0xffffb7ff1000), "r-xp", "[vdso]"),
            &unbacked((0xffffb7ff0000, 0xffffb7ff1000), "rwxp", "[vdso]"),
        ),
        // Extra, untrusted, deleted, or memfd file-backed executable mappings.
        guest.clone() + &line(0x900000000000, "r-xp", library(21), "/tmp/evil.so"),
        guest.clone()
            + &line(
                0x900000000000,
                "r-xp",
                library(22),
                "/usr/lib/libuntrusted.so",
            ),
        guest.clone() + &line(0x7f0000400000, "r-xp", library(13), &deleted_lib),
        guest.clone() + &line(0x7f0000300000, "r-xp", library(25), "/memfd:evil"),
        guest.clone()
            + &line(
                0x900000000000,
                "r-xp",
                library(23),
                "/memfd:payload (deleted)",
            ),
        // Unaccounted anonymous or named executable regions and moved caches.
        guest.clone() + &unbacked((0x7f0000200000, 0x7f0000201000), "r-xp", ""),
        guest.clone() + &unbacked((BASE + 0x1000, BASE + 0x2000), "rwxp", ""),
        moved((CACHE.0 + 0x1000, CACHE.1)),
        moved((CACHE.0, CACHE.1 - 0x1000)),
        format!(
            "{guest}{}",
            unbacked((0xa00000, 0xa21000), "rwxp", "[heap]")
        ),
        format!("{guest}{}", unbacked(CACHE, "rwxp", "[stack]")),
        format!("{guest}{}", unbacked(CACHE, "rwxp", "[anon:jit]")),
        guest.clone() + &line(0xffffb7ff2000, "r-xp", library(24), "[vdso]"),
    ] {
        let process = ocf_relay(&fixture, &maps);
        assert_eq!(check_ocf(&fixture, &process), Ok(false), "maps:\n{maps}");
    }

    // Also reject writable file-backed executable mappings on the prefixed path.
    let writable_prefixed = fixture.translated_relay(&guest.replace(
        &line(0x420000, "r-xp", pinned(), &python),
        &line(0x420000, "rwxp", pinned(), &python),
    ));
    assert_eq!(fixture.check(&writable_prefixed), Ok(false));
}

#[test]
fn ocf_reused_pid_or_changed_command_remains_a_writer() {
    let fixture = Fixture::new();
    let translator = ocf_translator(&fixture);
    let process = ocf_relay(&fixture, &fixture.guest_maps());
    assert_eq!(inspect(&process, &host(Some(translator.clone()))), Ok(true));

    let reused = host(Some(translator.clone()));
    let stat_path = process.join("stat");
    *reused.between.borrow_mut() = Some(Box::new(move || {
        std::fs::write(stat_path, stat(4243)).unwrap();
    }));
    assert_eq!(inspect(&process, &reused), Ok(false));
    std::fs::write(process.join("stat"), stat(4242)).unwrap();

    let changed = host(Some(translator));
    let cmdline = process.join("cmdline");
    *changed.between.borrow_mut() = Some(Box::new(move || {
        std::fs::write(cmdline, b"/usr/bin/python3\0-c\0pass\0").unwrap();
    }));
    assert_eq!(inspect(&process, &changed), Ok(false));
}

#[test]
fn ocf_relay_reaches_process_zero_finality_while_live_writers_still_block() {
    let fixture = Fixture::new();
    let guest = fixture.guest_maps();
    let relay_proc = ocf_relay(&fixture, &guest);
    let ocf_host = host(Some(ocf_translator(&fixture)));

    let proc_record = |pid: i32, started: u64| ProcessRecord {
        parent: 0,
        group: pid,
        session: pid,
        state: 'S',
        started,
    };
    let mut table = BTreeMap::from([(1, proc_record(1, 1)), (436, proc_record(436, 4242))]);
    let mut procs = BTreeMap::from([(436, relay_proc)]);

    let none = BTreeSet::new();

    // Genuine OCF control relay reaches process-zero finality.
    let ocf = |pid: i32| inspect(&procs[&pid], &ocf_host);
    assert_eq!(verify_absence_since(&table, 1, &[], &none, ocf), Ok(()));

    // Native supervisor still blocks finality on the same OCF-shaped process.
    let native_host = host(None);
    let native = |pid: i32| inspect(&procs[&pid], &native_host);
    assert!(verify_absence_since(&table, 1, &[], &none, native).is_err());

    // A different guest program behind the same OCF translator (even with the
    // exact relay argv and `(python3)` process name) keeps blocking finality.
    let spoofed_maps = line(0x200000, "r-xp", library(20), "/bin/bash") + &guest;
    let spoofed_writer = ocf_relay(&fixture, &spoofed_maps);
    table.insert(437, proc_record(437, 4245));
    procs.insert(437, spoofed_writer);
    let ocf = |pid: i32| inspect(&procs[&pid], &ocf_host);
    assert!(verify_absence_since(&table, 1, &[], &none, ocf).is_err());

    // An altered script behind the same OCF translator also keeps blocking finality.
    table.remove(&437);
    let script = args(&["/usr/bin/python3", "-I", "-u", "-c", "print('writer')"]);
    let altered_writer = fixture.process(&fixture.translator_path, &script, &guest);
    table.insert(438, proc_record(438, 4246));
    procs.insert(438, altered_writer);
    let ocf = |pid: i32| inspect(&procs[&pid], &ocf_host);
    assert!(verify_absence_since(&table, 1, &[], &none, ocf).is_err());
}

#[path = "writer_control_relay_revalidation_tests.rs"]
mod revalidation_tests;

#[test]
fn supervisor_discovery_reports_missing_executable_link_and_target() {
    let fixture = Fixture::new();
    let proc_self = fixture.root.join("proc-self-missing-exe");
    std::fs::create_dir(&proc_self).unwrap();
    assert!(matches!(
        translator_from_proc(&proc_self),
        Err(error) if error.starts_with("read supervisor executable link:")
    ));

    std::os::unix::fs::symlink(proc_self.join("missing-target"), proc_self.join("exe")).unwrap();
    assert!(matches!(
        translator_from_proc(&proc_self),
        Err(error) if error.starts_with("stat supervisor executable:")
    ));
}

#[test]
fn malformed_auxiliary_vectors_are_rejected_instead_of_losing_loader_exclusion() {
    let auxv = |pairs: &[(usize, usize)]| {
        pairs
            .iter()
            .flat_map(|(key, value)| key.to_ne_bytes().into_iter().chain(value.to_ne_bytes()))
            .collect::<Vec<u8>>()
    };
    let mut partial = auxv(&[(7, 1), (0, 0)]);
    partial.truncate(partial.len() - 1);
    for malformed in [
        partial,
        auxv(&[(7, 1)]),
        auxv(&[(7, 1), (7, 2), (0, 0)]),
        auxv(&[(0, 0), (7, 1), (0, 0)]),
    ] {
        assert_eq!(
            loader_base(&malformed),
            Err("malformed supervisor auxiliary vector".into())
        );
    }
}
