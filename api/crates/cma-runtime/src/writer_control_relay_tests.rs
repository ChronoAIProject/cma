use super::*;
use std::cell::{Cell, RefCell};
use std::path::PathBuf;

const LIBC: &str = "/usr/lib/x86_64-linux-gnu/libc.so.6";
const SOCKET: &str = "/usr/lib/python3.13/lib-dynload/_socket.cpython-313-x86_64-linux-gnu.so";
const BASE: u64 = 0x800000027000;
const CACHE: (u64, u64) = (0xeffff7ff8000, 0xefffffff8000);

fn expected() -> PathBuf {
    std::fs::canonicalize(cma_runtime_wire::runtime_control_relay::PROGRAM).unwrap()
}

fn pinned() -> FileIdentity {
    FileIdentity::of(&std::fs::metadata(expected()).unwrap())
}

fn args(values: &[&str]) -> Vec<Vec<u8>> {
    values.iter().map(|v| v.as_bytes().to_vec()).collect()
}

fn relay() -> Vec<Vec<u8>> {
    args(&cma_runtime_wire::runtime_control_relay::command())
}

fn library(inode: u64) -> FileIdentity {
    FileIdentity {
        device: (0, 0x53),
        inode,
    }
}

fn image(path: &str, identity: FileIdentity) -> Image<'_> {
    Image {
        path: path.as_bytes(),
        identity,
    }
}

fn line(start: u64, perms: &str, identity: FileIdentity, path: &str) -> String {
    format!(
        "{start:012x}-{:012x} {perms} 00000000 {:02x}:{:02x} {}                   {path}\n",
        start + 0x1000,
        identity.device.0,
        identity.device.1,
        identity.inode,
    )
}

/// A mapping with no device or inode, optionally named (`[heap]`, `[vdso]`).
fn unbacked((start, end): (u64, u64), perms: &str, name: &str) -> String {
    format!("{start:x}-{end:x} {perms} 0 00:00 0 {name}\n")
}

/// `/proc/<pid>/stat` whose command contains `) ` and whose field 22 is `start`.
fn stat(start: u64) -> String {
    format!("4242 (python3) x) S {} {start} 0 0\n", ["0"; 18].join(" "))
}

struct Fixture {
    root: PathBuf,
    translator_path: PathBuf,
    translator: Translator,
}

impl Fixture {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "cma-control-relay-proof-{}",
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir(&root).unwrap();
        let translator_path = root.join("binfmt-translator");
        std::fs::write(&translator_path, b"translator").unwrap();
        let translator = Translator {
            path: translator_path.as_os_str().as_bytes().to_vec(),
            identity: FileIdentity::of(&std::fs::metadata(&translator_path).unwrap()),
            base: BASE,
            code_caches: vec![CACHE],
            mode: TranslatorMode::Prefixed,
        };
        Self {
            root,
            translator_path,
            translator,
        }
    }

    /// A fake `/proc/<pid>` directory.
    fn process(&self, executable: &Path, command: &[Vec<u8>], maps: &str) -> PathBuf {
        let process = self
            .root
            .join(format!("proc-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir(&process).unwrap();
        std::os::unix::fs::symlink(executable, process.join("exe")).unwrap();
        let encoded: Vec<u8> = command
            .iter()
            .flat_map(|arg| arg.iter().copied().chain([0]))
            .collect();
        std::fs::write(process.join("cmdline"), encoded).unwrap();
        std::fs::write(process.join("maps"), maps).unwrap();
        std::fs::write(process.join("stat"), stat(4242)).unwrap();
        process
    }

    fn translated(&self, command: &[Vec<u8>]) -> Vec<Vec<u8>> {
        std::iter::once(self.translator.path.clone())
            .chain(command.iter().cloned())
            .collect()
    }

    fn guest_maps(&self) -> String {
        self.guest_maps_under(&self.translator)
    }

    /// A translated interpreter: guest image and trusted libraries, then the
    /// translator, its anonymous code cache and the kernel's code page.
    fn guest_maps_under(&self, translator: &Translator) -> String {
        let python = expected().display().to_string();
        [
            line(0x400000, "r--p", pinned(), &python),
            line(0x420000, "r-xp", pinned(), &python),
            line(0x7f0000000000, "r-xp", library(11), LIBC),
            line(0x7f0000100000, "r-xp", library(12), SOCKET),
            line(
                BASE,
                "r-xp",
                translator.identity,
                &String::from_utf8(translator.path.clone()).unwrap(),
            ),
            unbacked(CACHE, "rwxp", ""),
            unbacked((0xffffb7ff0000, 0xffffb7ff1000), "r-xp", "[vdso]"),
        ]
        .concat()
    }

    fn check(&self, process: &Path) -> Result<bool, String> {
        inspect(process, &host(Some(self.translator.clone())))
    }

    fn translated_relay(&self, maps: &str) -> PathBuf {
        self.process(&self.translator_path, &self.translated(&relay()), maps)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let cleanup = std::fs::remove_dir_all(&self.root);
        if !std::thread::panicking() {
            cleanup.expect("remove control relay fixture directory");
        }
    }
}

struct FakeHost {
    translator: Option<Translator>,
    self_exe: Option<(PathBuf, FileIdentity)>,
    consulted: Cell<bool>,
    between: RefCell<Option<Box<dyn FnOnce()>>>,
}

fn host(translator: Option<Translator>) -> FakeHost {
    FakeHost {
        translator,
        self_exe: None,
        consulted: Cell::new(false),
        between: RefCell::new(None),
    }
}

impl Host for FakeHost {
    fn translator(&self) -> Result<Option<Translator>, String> {
        self.consulted.set(true);
        Ok(self.translator.clone())
    }

    fn trusted_library(&self, path: &[u8], identity: FileIdentity) -> Result<bool, String> {
        // A host that would also trust a deleted library: the classifier refuses it.
        let deleted = format!("{LIBC} (deleted)");
        let trusted = [(LIBC, 11), (SOCKET, 12), (deleted.as_str(), 13)];
        Ok(trusted
            .iter()
            .any(|(n, i)| path == n.as_bytes() && identity == library(*i)))
    }

    fn self_executable(&self) -> Result<Option<(PathBuf, FileIdentity)>, String> {
        Ok(self.self_exe.clone())
    }

    fn before_revalidation(&self) {
        if let Some(change) = self.between.borrow_mut().take() {
            change();
        }
    }
}

#[test]
fn native_relay_is_exempt_without_consulting_a_translator() {
    let fixture = Fixture::new();
    let process = fixture.process(&expected(), &relay(), "");
    let host = host(Some(fixture.translator.clone()));
    assert_eq!(inspect(&process, &host), Ok(true));
    assert!(!host.consulted.get());
}

#[test]
fn a_different_interpreter_remains_a_writer() {
    let fixture = Fixture::new();
    let unexpected = Path::new("/unexpected/interpreter");
    let other = fixture.root.join("other-file");
    std::fs::write(&other, b"other").unwrap();
    let native = fixture.process(&other, &relay(), &fixture.guest_maps());
    assert_eq!(inspect(&native, &host(None)), Ok(false));
    let translated = fixture.process(
        unexpected,
        &fixture.translated(&relay()),
        &fixture.guest_maps(),
    );
    assert_eq!(fixture.check(&translated), Ok(false));
    // The relay's executable must be the supervisor's translator file, even
    // when its mappings name a translator at the same path.
    let mut impostor = fixture.translator.clone();
    impostor.identity = FileIdentity::of(&std::fs::metadata(&other).unwrap());
    let process = fixture.translated_relay(&fixture.guest_maps_under(&impostor));
    assert_eq!(inspect(&process, &host(Some(impostor.clone()))), Ok(false));
    let renamed = fixture.process(&other, &fixture.translated(&relay()), &fixture.guest_maps());
    assert_eq!(fixture.check(&renamed), Ok(false));
}

#[test]
fn translated_relay_is_exempt_only_under_the_supervisors_own_translator() {
    let fixture = Fixture::new();
    let process = fixture.translated_relay(&fixture.guest_maps());
    assert_eq!(fixture.check(&process), Ok(true));
    assert_eq!(inspect(&process, &host(None)), Ok(false));
    let mut elsewhere = fixture.translator.clone();
    elsewhere.path = b"/other/translator".to_vec();
    assert_eq!(inspect(&process, &host(Some(elsewhere))), Ok(false));
}

/// Anonymous code must match a supervisor code-cache interval exactly.
#[test]
fn every_executable_mapping_needs_an_owner() {
    let fixture = Fixture::new();
    let path = String::from_utf8(fixture.translator.path.clone()).unwrap();
    let cache = unbacked(CACHE, "rwxp", "");
    let supervisor = [
        line(0x555555554000, "r-xp", library(1), "/srv/supervisor"),
        line(BASE, "r-xp", fixture.translator.identity, &path),
        cache.clone(),
    ]
    .concat();
    let live = binfmt_translator(
        supervisor.as_bytes(),
        image("/srv/supervisor", library(1)),
        None,
        Some(path.as_bytes()),
    )
    .expect("supervisor maps should decode")
    .expect("supervisor maps should identify the translator");
    assert_eq!(live, fixture.translator);
    let (mut none, mut other) = (live.clone(), live.clone());
    none.code_caches.clear();
    other.code_caches = vec![(BASE + 0x1000, BASE + 0x2000)];
    let guest = fixture.guest_maps();
    let below = unbacked((0x7f0000200000, 0x7f0000201000), "r-xp", "");
    let above = unbacked((BASE + 0x1000, BASE + 0x2000), "rwxp", "");
    let evil = line(0x900000000000, "r-xp", library(21), "/tmp/evil.so");
    let moved = |range| guest.replace(&cache, &unbacked(range, "rwxp", ""));
    for (maps, translator, relay) in [
        // Unattributed anonymous code below the translator base.
        (guest.clone() + &below, &live, false),
        // Unattributed above the base: an extra region, or the relay's cache
        // when the supervisor maps no cache or a different range.
        (guest.clone() + &above, &live, false),
        (guest.clone(), &none, false),
        (guest.clone(), &other, false),
        // An unrecognized file-backed image.
        (guest.clone() + &evil, &live, false),
        // No additional mapping, with or without a code cache.
        (guest.clone(), &live, true),
        (guest.replace(&cache, ""), &none, true),
        // The same cache at any other start or end is unattributed.
        (moved((CACHE.0 + 0x1000, CACHE.1)), &live, false),
        (moved((CACHE.0, CACHE.1 - 0x1000)), &live, false),
        (moved((CACHE.0 - 0x1000, CACHE.1 + 0x1000)), &live, false),
    ] {
        let process = fixture.translated_relay(&maps);
        let host = host(Some(translator.clone()));
        assert_eq!(inspect(&process, &host), Ok(relay), "maps:\n{maps}");
    }
}

#[test]
fn other_executable_images_remain_writers() {
    let fixture = Fixture::new();
    let python = expected().display().to_string();
    let guest = fixture.guest_maps();
    let deleted = format!("{LIBC} (deleted)");
    let mut replaced = pinned();
    replaced.inode += 1;
    let py = line(0x420000, "r-xp", pinned(), &python);
    let extra = |addr, ino, path| guest.clone() + &line(addr, "r-xp", library(ino), path);
    for maps in [
        String::new(),
        // Another program is the guest image and maps the interpreter later.
        line(0x200000, "r-xp", library(20), "/bin/bash") + &guest,
        extra(0x900000000000, 22, "/usr/lib/libuntrusted.so"),
        extra(0x900000000000, 23, "/memfd:payload (deleted)"),
        guest.replace("r-xp", "r--p"),
        // Only trusted libraries and the translator execute: no guest program.
        guest.replace(&py, ""),
        guest.replace(&py, &line(0x420000, "r-xp", replaced, &python)),
        guest.replace(&format!(" {python}\n"), &format!(" {python} (deleted)\n")),
        // Executable memory the relay never creates: anonymous code before
        // the guest program, and named or file-less regions.
        format!("{}{guest}", unbacked((0x300000, 0x301000), "r-xp", "")),
        guest.clone() + &unbacked((0xa00000, 0xa21000), "rwxp", "[heap]"),
        guest.clone() + &unbacked((0xa00000, 0xa21000), "r-xp", "[heap]"),
        format!("{guest}{}", unbacked(CACHE, "rwxp", "[stack]")),
        format!("{guest}{}", unbacked(CACHE, "rwxp", "[anon:jit]")),
        extra(0xffffb7ff2000, 24, "[vdso]"),
        extra(0x7f0000300000, 25, "/memfd:evil"),
        extra(0x7f0000400000, 13, &deleted),
    ] {
        let process = fixture.translated_relay(&maps);
        assert_eq!(fixture.check(&process), Ok(false), "maps:\n{maps}");
    }
}

#[test]
fn a_reused_pid_or_changed_command_remains_a_writer() {
    let fixture = Fixture::new();
    let cases = [
        (expected(), relay(), None),
        (
            fixture.translator_path.clone(),
            fixture.translated(&relay()),
            Some(fixture.translator.clone()),
        ),
    ];
    for (executable, command, translator) in cases {
        let process = fixture.process(&executable, &command, &fixture.guest_maps());
        assert_eq!(inspect(&process, &host(translator.clone())), Ok(true));

        let reused = host(translator.clone());
        let stat_path = process.join("stat");
        *reused.between.borrow_mut() = Some(Box::new(move || {
            std::fs::write(stat_path, stat(4243)).unwrap();
        }));
        assert_eq!(inspect(&process, &reused), Ok(false));
        std::fs::write(process.join("stat"), stat(4242)).unwrap();

        let changed = host(translator.clone());
        let cmdline = process.join("cmdline");
        *changed.between.borrow_mut() = Some(Box::new(move || {
            std::fs::write(cmdline, b"/usr/bin/python3\0-c\0pass\0").unwrap();
        }));
        assert_eq!(inspect(&process, &changed), Ok(false));
    }
}

#[test]
fn an_altered_command_remains_a_writer() {
    let fixture = Fixture::new();
    let script = args(&["/usr/bin/python3", "-I", "-u", "-c", "print('not a relay')"]);
    let native = fixture.process(&expected(), &script, "");
    assert_eq!(inspect(&native, &host(None)), Ok(false));
    let translator = fixture.translator.path.clone();
    for command in [
        fixture.translated(&script),
        [args(&["/other/translator"]), relay()].concat(),
        [vec![translator.clone(), translator], relay()].concat(),
        [vec![Vec::new()], relay()].concat(),
        relay(),
    ] {
        let process = fixture.process(&fixture.translator_path, &command, &fixture.guest_maps());
        assert_eq!(fixture.check(&process), Ok(false), "{command:?}");
    }
}

#[test]
fn supervisor_translator_is_the_one_foreign_executable_program_mapping() {
    let own = library(1);
    let own_image = image("/usr/local/bin/layer4-runtime", own);
    let base = 0x7f0000400000;
    let supervisor = line(0x555555554000, "r-xp", own, "/usr/local/bin/layer4-runtime");
    let loader = "/usr/lib/x86_64-linux-gnu/ld-linux-x86-64.so.2";
    let native = [
        supervisor.clone(),
        line(0x7f0000000000, "r-xp", library(11), LIBC),
        line(base, "r--p", library(30), loader),
        line(base + 0x1000, "r-xp", library(30), loader),
        "7fff00000000-7fff00001000 r-xp 00000000 00:00 0                          [vdso]\n".into(),
    ]
    .concat();
    let find =
        |maps: &str, argv0| binfmt_translator(maps.as_bytes(), own_image, Some(base), Some(argv0));
    assert_eq!(find(&native, LIBC.as_bytes()), Ok(None));
    let result = binfmt_translator(native.as_bytes(), own_image, None, Some(loader.as_bytes()));
    assert_eq!(result, Ok(None));
    let translator = "/opt/binfmt/translator";
    let found = Translator {
        path: translator.as_bytes().to_vec(),
        identity: library(2),
        base: BASE - 0x27000,
        code_caches: vec![CACHE],
        mode: TranslatorMode::Prefixed,
    };
    let translated = native
        + &unbacked((0x7f0000600000, 0x7f0000601000), "r-xp", "")
        + &line(BASE - 0x27000, "r--p", library(2), translator)
        + &line(BASE, "r-xp", library(2), translator)
        + &unbacked((BASE + 0x1000, BASE + 0x2000), "rw-p", "")
        + &unbacked(CACHE, "rwxp", "");
    assert_eq!(find(&translated, translator.as_bytes()), Ok(Some(found)));
    let ambiguous = translated + &line(0x900000000000, "r-xp", library(3), "/opt/binfmt/other");
    assert_eq!(find(&ambiguous, translator.as_bytes()), Ok(None));
    let bare = [
        supervisor,
        line(base, "r--p", library(31), "/lib/ld-bare"),
        line(base + 0x1000, "r-xp", library(31), "/lib/ld-bare"),
    ]
    .concat();
    assert_eq!(find(&bare, b"/lib/ld-bare"), Ok(None));
    let discovered = binfmt_translator(bare.as_bytes(), own_image, None, Some(b"/lib/ld-bare"));
    assert!(matches!(discovered, Ok(Some(_))));
}

#[cfg(target_os = "linux")]
#[test]
fn a_native_supervisor_has_no_translator() {
    assert_eq!(LiveHost.translator(), Ok(None));
}

#[test]
fn auxiliary_vector_names_the_loader_base() {
    let auxv = |pairs: &[(usize, usize)]| {
        pairs
            .iter()
            .flat_map(|(key, value)| key.to_ne_bytes().into_iter().chain(value.to_ne_bytes()))
            .collect::<Vec<u8>>()
    };
    assert_eq!(
        loader_base(&auxv(&[(3, 0x40), (7, 0x7f0000400000), (0, 0)])),
        Ok(Some(0x7f0000400000))
    );
    assert_eq!(loader_base(&auxv(&[(3, 0x40), (0, 0)])), Ok(None));
    assert_eq!(loader_base(&auxv(&[(7, 0), (0, 0)])), Ok(None));
}

#[test]
fn trusted_libraries_are_root_owned_read_only_shared_objects() {
    for path in [
        LIBC,
        SOCKET,
        "/lib/ld-musl-x86_64.so.1",
        "/usr/lib/x86_64-linux-gnu/libz.so.1.3.1",
    ] {
        assert!(library_path(path.as_bytes()), "{path}");
    }
    for path in [
        "/tmp/evil.so",
        "/usr/local/lib/libx.so",
        "/usr/lib/python3.13",
        "/usr/lib/../tmp/x.so",
        "/usr/lib/./x.so",
        "/usr/lib/libx.sox",
        "/usr/lib/.so",
        "/bin/bash",
    ] {
        assert!(!library_path(path.as_bytes()), "{path}");
    }
    assert!(root_owned_read_only(0, 0o100644));
    assert!(root_owned_read_only(0, 0o100755));
    assert!(!root_owned_read_only(0, 0o100664));
    assert!(!root_owned_read_only(0, 0o100646));
    assert!(!root_owned_read_only(1000, 0o100644));
}

#[test]
fn maps_and_stat_fields_match_linux_encoding() {
    // Captured from a translated process: st_dev 0x1000a6 is printed as 00:1a6.
    assert_eq!(device_numbers(0x1000a6), (0, 0x1a6));
    assert_eq!(device_numbers(0x53), (0, 0x53));
    assert_eq!(device_numbers(0xfd01), (0xfd, 0x01));
    let line =
        "555555555000-555555556000 r-xp 00001000 00:1a6 1350811                   /usr/bin/python3.12";
    let image = MappedImage::parse(line.as_bytes()).unwrap();
    assert_eq!(image.start, 0x555555555000);
    assert!(image.executable() && !image.writable());
    assert_eq!(
        (image.identity.device, image.identity.inode),
        ((0, 0x1a6), 1350811)
    );
    assert_eq!(image.path, b"/usr/bin/python3.12");

    let fixture = Fixture::new();
    let process = fixture.process(&expected(), &relay(), "");
    assert_eq!(start_time(&process).unwrap(), 4242);
    std::fs::write(process.join("stat"), "4242 (python3 S 0").unwrap();
    assert!(start_time(&process).is_err());
}

#[test]
fn self_binary_sync_relay_is_exempt_only_with_exact_argv_and_identity() {
    let fixture = Fixture::new();
    let self_bin = fixture.root.join("layer4-runtime");
    std::fs::write(&self_bin, b"supervisor-bin").unwrap();
    let self_id = FileIdentity::of(&std::fs::metadata(&self_bin).unwrap());
    let mut host = host(None);
    host.self_exe = Some((self_bin.clone(), self_id));

    for argv in [
        args(&[
            cma_runtime_wire::runtime::DEFAULT_SUPERVISOR_PROGRAM,
            "--relay",
        ]),
        args(&[
            cma_runtime_wire::runtime::DEFAULT_SUPERVISOR_PROGRAM,
            "--relay",
            "9090",
        ]),
        args(&[
            cma_runtime_wire::runtime::DEFAULT_SUPERVISOR_PROGRAM,
            "--relay",
            "--port",
            "9090",
        ]),
        args(&[self_bin.to_str().unwrap(), "--relay", "9090"]),
    ] {
        let process = fixture.process(&self_bin, &argv, "");
        assert_eq!(inspect(&process, &host), Ok(true), "{argv:?}");
    }

    for rejected in [
        args(&[
            cma_runtime_wire::runtime::DEFAULT_SUPERVISOR_PROGRAM,
            "--relay",
            "8080",
        ]),
        args(&[
            cma_runtime_wire::runtime::DEFAULT_SUPERVISOR_PROGRAM,
            "--relay",
            "--port",
            "8080",
        ]),
        args(&[
            cma_runtime_wire::runtime::DEFAULT_SUPERVISOR_PROGRAM,
            "--serve",
        ]),
        args(&["/other/binary", "--relay", "9090"]),
    ] {
        let process = fixture.process(&self_bin, &rejected, "");
        assert_eq!(inspect(&process, &host), Ok(false), "{rejected:?}");
    }

    let other_bin = fixture.root.join("impostor");
    std::fs::write(&other_bin, b"other").unwrap();
    let impostor = fixture.process(
        &other_bin,
        &args(&[
            cma_runtime_wire::runtime::DEFAULT_SUPERVISOR_PROGRAM,
            "--relay",
            "9090",
        ]),
        "",
    );
    assert_eq!(inspect(&impostor, &host), Ok(false));
}

#[test]
fn translated_self_binary_sync_relay_verifies_supervisor_maps() {
    let fixture = Fixture::new();
    let self_bin = fixture.root.join("layer4-runtime");
    std::fs::write(&self_bin, b"supervisor-bin").unwrap();
    let self_id = FileIdentity::of(&std::fs::metadata(&self_bin).unwrap());
    let mut translator = fixture.translator.clone();
    translator.mode = TranslatorMode::PreservesArgv0;
    let mut host = host(Some(translator.clone()));
    host.self_exe = Some((self_bin.clone(), self_id));

    let valid_maps = [
        line(0x420000, "r-xp", self_id, &self_bin.display().to_string()),
        line(0x7f0000000000, "r-xp", library(11), LIBC),
        line(
            BASE,
            "r-xp",
            translator.identity,
            &String::from_utf8(translator.path.clone()).unwrap(),
        ),
        unbacked(CACHE, "rwxp", ""),
        unbacked((0xffffb7ff0000, 0xffffb7ff1000), "r-xp", "[vdso]"),
    ]
    .concat();
    let argv = args(&[
        cma_runtime_wire::runtime::DEFAULT_SUPERVISOR_PROGRAM,
        "--relay",
        "9090",
    ]);
    let translated_valid = fixture.process(&fixture.translator_path, &argv, &valid_maps);
    assert_eq!(inspect(&translated_valid, &host), Ok(true));

    // A spoofed binary running under the same translator with the same argv
    // must still be rejected as a writer.
    let other_bin = fixture.root.join("impostor");
    std::fs::write(&other_bin, b"other").unwrap();
    let other_id = FileIdentity::of(&std::fs::metadata(&other_bin).unwrap());
    let spoofed_maps = valid_maps
        .replace(
            &self_bin.display().to_string(),
            &other_bin.display().to_string(),
        )
        .replace(
            &format!("{} ", self_id.inode),
            &format!("{} ", other_id.inode),
        );
    let translated_impostor = fixture.process(&fixture.translator_path, &argv, &spoofed_maps);
    assert_eq!(inspect(&translated_impostor, &host), Ok(false));
}

#[path = "writer_control_relay_ocf_tests.rs"]
mod ocf_tests;
