use super::*;
use crate::writer_process::{verify_absence_since, ProcessRecord};
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

type Hook = Box<dyn FnOnce()>;

/// Host backed by a real fake `/proc/self` directory so tests exercise the
/// connected `translator_from_proc` -> `binfmt_translator` -> `inspect` path.
struct ProcBackedHost {
    proc_self: PathBuf,
    between: RefCell<Option<Hook>>,
    translator_calls: Cell<usize>,
    on_translator_call: RefCell<Option<(usize, Hook)>>,
    closing_calls: Cell<usize>,
    on_closing_call: RefCell<Option<(usize, Hook)>>,
}

impl ProcBackedHost {
    fn new(fixture: &Fixture, supervisor_maps: &str) -> Self {
        let proc_self = fixture
            .root
            .join(format!("proc-self-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir(&proc_self).unwrap();
        std::os::unix::fs::symlink(&fixture.translator_path, proc_self.join("exe")).unwrap();
        std::fs::write(proc_self.join("maps"), supervisor_maps).unwrap();
        std::fs::write(
            proc_self.join("auxv"),
            [0; 2 * std::mem::size_of::<usize>()],
        )
        .unwrap();
        let command: Vec<_> = fixture.translator.path.iter().copied().chain([0]).collect();
        std::fs::write(proc_self.join("cmdline"), command).unwrap();
        Self {
            proc_self,
            between: RefCell::new(None),
            translator_calls: Cell::new(0),
            on_translator_call: RefCell::new(None),
            closing_calls: Cell::new(0),
            on_closing_call: RefCell::new(None),
        }
    }

    fn on_revalidation(&self, action: impl FnOnce() + 'static) {
        *self.between.borrow_mut() = Some(Box::new(action));
    }

    fn on_translator(&self, call: usize, action: impl FnOnce() + 'static) {
        *self.on_translator_call.borrow_mut() = Some((call, Box::new(action)));
    }

    fn on_closing(&self, call: usize, action: impl FnOnce() + 'static) {
        *self.on_closing_call.borrow_mut() = Some((call, Box::new(action)));
    }
}

impl Host for ProcBackedHost {
    fn translator(&self) -> Result<Option<Translator>, String> {
        let call = self.translator_calls.get() + 1;
        self.translator_calls.set(call);
        if self
            .on_translator_call
            .borrow()
            .as_ref()
            .is_some_and(|(target, _)| *target == call)
        {
            if let Some((_, action)) = self.on_translator_call.borrow_mut().take() {
                action();
            }
        }
        translator_from_proc(&self.proc_self)
    }

    fn trusted_library(&self, path: &[u8], identity: FileIdentity) -> Result<bool, String> {
        host(None).trusted_library(path, identity)
    }

    fn before_revalidation(&self) {
        if let Some(change) = self.between.borrow_mut().take() {
            change();
        }
    }

    fn before_closing_start_check(&self) {
        let call = self.closing_calls.get() + 1;
        self.closing_calls.set(call);
        if self
            .on_closing_call
            .borrow()
            .as_ref()
            .is_some_and(|(target, _)| *target == call)
        {
            if let Some((_, action)) = self.on_closing_call.borrow_mut().take() {
                action();
            }
        }
    }
}

fn ocf_supervisor_maps(fixture: &Fixture) -> String {
    let translator = String::from_utf8(fixture.translator.path.clone()).unwrap();
    [
        line(
            0x400000,
            "r--p",
            library(1),
            "/usr/local/bin/layer4-runtime",
        ),
        line(
            0x420000,
            "r-xp",
            library(1),
            "/usr/local/bin/layer4-runtime",
        ),
        line(0x7f0000000000, "r-xp", library(11), LIBC),
        line(
            BASE - 0x27000,
            "r--p",
            fixture.translator.identity,
            &translator,
        ),
        line(BASE, "r-xp", fixture.translator.identity, &translator),
        unbacked(CACHE, "rwxp", ""),
        unbacked((0xffffb7ff0000, 0xffffb7ff1000), "r-xp", "[vdso]"),
    ]
    .concat()
}

fn record(pid: i32, started: u64) -> ProcessRecord {
    ProcessRecord {
        parent: 0,
        group: pid,
        session: pid,
        state: 'S',
        started,
    }
}

#[test]
fn connected_ocf_discovery_and_session_finality() {
    let fixture = Fixture::new();
    let proc_host = ProcBackedHost::new(&fixture, &ocf_supervisor_maps(&fixture));
    let guest = fixture.guest_maps();
    let relay_proc = ocf_relay(&fixture, &guest);

    assert_eq!(inspect(&relay_proc, &proc_host), Ok(true));

    let mut table = BTreeMap::from([(1, record(1, 1)), (436, record(436, 4242))]);
    let mut procs = BTreeMap::from([(436, relay_proc)]);
    let none = BTreeSet::new();
    let relay = |pid: i32| inspect(&procs[&pid], &proc_host);
    assert_eq!(verify_absence_since(&table, 1, &[], &none, relay), Ok(()));

    // An unrelated live process behind the same discovered OCF translator blocks finality.
    let writer = ocf_relay(
        &fixture,
        &(line(0x200000, "r-xp", library(20), "/bin/bash") + &guest),
    );
    table.insert(437, record(437, 4245));
    procs.insert(437, writer);
    let relay = |pid: i32| inspect(&procs[&pid], &proc_host);
    assert!(verify_absence_since(&table, 1, &[], &none, relay).is_err());
}

#[test]
fn second_observation_exe_and_maps_drift_remains_a_writer() {
    let fixture = Fixture::new();
    let guest = fixture.guest_maps();
    let sup_maps = ocf_supervisor_maps(&fixture);

    // 1. OCF relay exe changes to another file/inode while start_time and argv stay constant.
    let other = fixture.root.join("drifted-exe");
    std::fs::write(&other, b"drifted").unwrap();
    let process = ocf_relay(&fixture, &guest);
    let proc_host = ProcBackedHost::new(&fixture, &sup_maps);
    let exe_link = process.join("exe");
    let other_exe = other.clone();
    proc_host.on_revalidation(move || {
        std::fs::remove_file(&exe_link).unwrap();
        std::os::unix::fs::symlink(&other_exe, &exe_link).unwrap();
    });
    assert_eq!(inspect(&process, &proc_host), Ok(false));

    // 2. OCF relay maps gain an unaccounted executable mapping while start_time/argv/exe stay constant.
    let process = ocf_relay(&fixture, &guest);
    let proc_host = ProcBackedHost::new(&fixture, &sup_maps);
    let maps_path = process.join("maps");
    let evil = guest.clone() + &line(0x900000000000, "r-xp", library(21), "/tmp/evil.so");
    proc_host.on_revalidation(move || std::fs::write(maps_path, evil).unwrap());
    assert_eq!(inspect(&process, &proc_host), Ok(false));

    // 3. OCF relay maps become writable (`rwxp`) between observations.
    let process = ocf_relay(&fixture, &guest);
    let proc_host = ProcBackedHost::new(&fixture, &sup_maps);
    let maps_path = process.join("maps");
    let writable = guest.replace(
        &line(0x7f0000000000, "r-xp", library(11), LIBC),
        &line(0x7f0000000000, "rwxp", library(11), LIBC),
    );
    proc_host.on_revalidation(move || std::fs::write(maps_path, writable).unwrap());
    assert_eq!(inspect(&process, &proc_host), Ok(false));

    // 4. OCF relay maps drift between two individually valid executable sets (drop SOCKET or change offset).
    for drifted in [
        guest.replace(&line(0x7f0000100000, "r-xp", library(12), SOCKET), ""),
        guest.replace("r-xp 00000000 00:53 11", "r-xp 00001000 00:53 11"),
    ] {
        let process = ocf_relay(&fixture, &guest);
        let proc_host = ProcBackedHost::new(&fixture, &sup_maps);
        let maps_path = process.join("maps");
        proc_host.on_revalidation(move || std::fs::write(maps_path, drifted).unwrap());
        assert_eq!(inspect(&process, &proc_host), Ok(false));
    }

    // 5. Supervisor translator cache changes alongside relay cache between observations.
    let process = ocf_relay(&fixture, &guest);
    let proc_host = ProcBackedHost::new(&fixture, &sup_maps);
    let sup_path = proc_host.proc_self.join("maps");
    let relay_path = process.join("maps");
    let shifted = (CACHE.0 + 0x1000, CACHE.1);
    let old_cache = unbacked(CACHE, "rwxp", "");
    let new_cache = unbacked(shifted, "rwxp", "");
    let sup_shifted = sup_maps.replace(&old_cache, &new_cache);
    let relay_shifted = guest.replace(&old_cache, &new_cache);
    proc_host.on_revalidation(move || {
        std::fs::write(sup_path, sup_shifted).unwrap();
        std::fs::write(relay_path, relay_shifted).unwrap();
    });
    assert_eq!(inspect(&process, &proc_host), Ok(false));

    // 6. Prefixed relay maps drift between observations with constant start_time/argv/exe.
    let prefixed = fixture.translated_relay(&guest);
    let prefixed_host = host(Some(fixture.translator.clone()));
    let maps_path = prefixed.join("maps");
    let evil_prefixed = guest.clone() + &line(0x900000000000, "r-xp", library(21), "/tmp/evil.so");
    *prefixed_host.between.borrow_mut() = Some(Box::new(move || {
        std::fs::write(maps_path, evil_prefixed).unwrap()
    }));
    assert_eq!(inspect(&prefixed, &prefixed_host), Ok(false));

    // 7. Native relay exe drifts between observations with constant start_time and argv.
    let native = fixture.process(&expected(), &relay(), "");
    let native_host = host(None);
    let exe_link = native.join("exe");
    *native_host.between.borrow_mut() = Some(Box::new(move || {
        std::fs::remove_file(&exe_link).unwrap();
        std::os::unix::fs::symlink(&other, &exe_link).unwrap();
    }));
    assert_eq!(inspect(&native, &native_host), Ok(false));
}

#[test]
fn malformed_maps_records_are_rejected_in_supervisor_and_relay() {
    let fixture = Fixture::new();
    let guest = fixture.guest_maps();
    let sup_maps = ocf_supervisor_maps(&fixture);
    let translator = String::from_utf8(fixture.translator.path.clone()).unwrap();
    let own = Image {
        path: translator.as_bytes(),
        identity: fixture.translator.identity,
    };
    assert!(parse_maps(guest.as_bytes()).is_some());
    assert!(matches!(
        binfmt_translator(sup_maps.as_bytes(), own, None, None),
        Ok(Some(_))
    ));

    for bad_line in [
        "not a maps line\n",
        "00420000-00421000 r-x 00000000 00:53 11 /usr/lib/x86_64-linux-gnu/libc.so.6\n",
        "00420000-00421000 r-x? 00000000 00:53 11 /usr/lib/x86_64-linux-gnu/libc.so.6\n",
        "00420000-00421000 r-Xp 00000000 00:53 11 /usr/lib/x86_64-linux-gnu/libc.so.6\n",
        "00421000-00421000 r-xp 00000000 00:53 11 /usr/lib/x86_64-linux-gnu/libc.so.6\n",
        "00422000-00421000 r-xp 00000000 00:53 11 /usr/lib/x86_64-linux-gnu/libc.so.6\n",
        "00420000-00421000 r-xp nothex 00:53 11 /usr/lib/x86_64-linux-gnu/libc.so.6\n",
        "00420000-00421000 r-xp +0 00:53 11 /usr/lib/x86_64-linux-gnu/libc.so.6\n",
        "00420000-00421000 r-xp 00000000 baddev 11 /usr/lib/x86_64-linux-gnu/libc.so.6\n",
        "00420000-00421000 r-xp 00000000 00:53 badino /usr/lib/x86_64-linux-gnu/libc.so.6\n",
        "00420000-00421000 r-xp 00000000 00:53 11\n",
        " 00420000-00421000 r-xp 00000000 00:53 11 /usr/lib/x86_64-linux-gnu/libc.so.6\n",
        "\n",
    ] {
        // Supervisor discovery rejects any malformed line rather than dropping it.
        let bad_sup = format!("{sup_maps}{bad_line}");
        assert_eq!(
            binfmt_translator(bad_sup.as_bytes(), own, None, None),
            Err("malformed supervisor mappings".into()),
            "supervisor accepted bad line: {bad_line:?}"
        );
        let proc_host = ProcBackedHost::new(&fixture, &bad_sup);
        let valid_relay = ocf_relay(&fixture, &guest);
        assert_eq!(
            inspect(&valid_relay, &proc_host),
            Err("malformed supervisor mappings".into())
        );

        // Relay classification rejects any malformed line on both OCF and prefixed paths.
        let bad_guest = format!("{guest}{bad_line}");
        let bad_ocf = ocf_relay(&fixture, &bad_guest);
        assert_eq!(
            check_ocf(&fixture, &bad_ocf),
            Ok(false),
            "OCF relay accepted bad line: {bad_line:?}"
        );
        let bad_prefixed = fixture.translated_relay(&bad_guest);
        assert_eq!(
            fixture.check(&bad_prefixed),
            Ok(false),
            "prefixed relay accepted bad line: {bad_line:?}"
        );
    }
}

#[test]
fn live_missing_proc_entry_remains_a_writer_while_confirmed_exit_clears() {
    let fixture = Fixture::new();
    let guest = fixture.guest_maps();
    let sup_maps = ocf_supervisor_maps(&fixture);

    // Missing maps, exe, or cmdline while `/proc/<pid>/stat` is still live remains a writer.
    for entry in ["maps", "exe", "cmdline"] {
        let before = ocf_relay(&fixture, &guest);
        std::fs::remove_file(before.join(entry)).unwrap();
        let proc_host = ProcBackedHost::new(&fixture, &sup_maps);
        assert_eq!(inspect(&before, &proc_host), Ok(false), "before {entry}");

        let during = ocf_relay(&fixture, &guest);
        let proc_host = ProcBackedHost::new(&fixture, &sup_maps);
        let target = during.join(entry);
        proc_host.on_revalidation(move || std::fs::remove_file(target).unwrap());
        assert_eq!(inspect(&during, &proc_host), Ok(false), "during {entry}");
    }

    // Reused PID (stat start_time changed) with missing maps also remains a writer.
    let reused = ocf_relay(&fixture, &guest);
    let proc_host = ProcBackedHost::new(&fixture, &sup_maps);
    let stat_path = reused.join("stat");
    let maps_path = reused.join("maps");
    proc_host.on_revalidation(move || {
        std::fs::write(stat_path, stat(4243)).unwrap();
        std::fs::remove_file(maps_path).unwrap();
    });
    assert_eq!(inspect(&reused, &proc_host), Ok(false));

    // Confirmed process exit (entire `/proc/<pid>` including `stat` gone) clears the writer.
    let gone_before = fixture.root.join("proc-already-exited");
    let proc_host = ProcBackedHost::new(&fixture, &sup_maps);
    assert_eq!(inspect(&gone_before, &proc_host), Ok(true));

    let gone_during = ocf_relay(&fixture, &guest);
    let proc_host = ProcBackedHost::new(&fixture, &sup_maps);
    let dir = gone_during.clone();
    proc_host.on_revalidation(move || std::fs::remove_dir_all(dir).unwrap());
    assert_eq!(inspect(&gone_during, &proc_host), Ok(true));
}

#[test]
fn pid_reuse_during_observation_is_rejected_by_closing_start_check() {
    let fixture = Fixture::new();
    let guest = fixture.guest_maps();
    let sup_maps = ocf_supervisor_maps(&fixture);

    // 1. OCF: PID reused mid-second-observation (after opening start_time, cmdline, exe)
    //    while the second snapshot's remaining reads still succeed.
    let process = ocf_relay(&fixture, &guest);
    let proc_host = ProcBackedHost::new(&fixture, &sup_maps);
    let stat_path = process.join("stat");
    proc_host.on_translator(2, move || std::fs::write(stat_path, stat(4243)).unwrap());
    assert_eq!(inspect(&process, &proc_host), Ok(false));

    // 2. OCF: PID reused after the second snapshot reads maps, before the closing check.
    let process = ocf_relay(&fixture, &guest);
    let proc_host = ProcBackedHost::new(&fixture, &sup_maps);
    let stat_path = process.join("stat");
    proc_host.on_closing(2, move || std::fs::write(stat_path, stat(4243)).unwrap());
    assert_eq!(inspect(&process, &proc_host), Ok(false));

    // 3. OCF: PID reused during the first observation before its closing check.
    let process = ocf_relay(&fixture, &guest);
    let proc_host = ProcBackedHost::new(&fixture, &sup_maps);
    let stat_path = process.join("stat");
    proc_host.on_closing(1, move || std::fs::write(stat_path, stat(4243)).unwrap());
    assert_eq!(inspect(&process, &proc_host), Ok(false));

    // 4. Native: PID reused during the second observation before its closing check.
    let native = fixture.process(&expected(), &relay(), "");
    let proc_host = ProcBackedHost::new(&fixture, &sup_maps);
    let stat_path = native.join("stat");
    proc_host.on_closing(2, move || std::fs::write(stat_path, stat(4243)).unwrap());
    assert_eq!(inspect(&native, &proc_host), Ok(false));

    // 5. Confirmed exit before the second closing check (stat vanished) clears the writer.
    let exiting = ocf_relay(&fixture, &guest);
    let proc_host = ProcBackedHost::new(&fixture, &sup_maps);
    let dir = exiting.clone();
    proc_host.on_closing(2, move || std::fs::remove_dir_all(dir).unwrap());
    assert_eq!(inspect(&exiting, &proc_host), Ok(true));

    // 6. Malformed stat at the closing check fails closed with Err.
    let malformed = ocf_relay(&fixture, &guest);
    let proc_host = ProcBackedHost::new(&fixture, &sup_maps);
    let stat_path = malformed.join("stat");
    proc_host.on_closing(2, move || std::fs::write(stat_path, "4242 (bad").unwrap());
    assert!(inspect(&malformed, &proc_host).is_err());
}

#[path = "writer_control_relay_self_exe_tests.rs"]
mod self_exe_tests;
