/// Trusted provider-rendered maintenance command; never user-supplied exec.
/// The lifecycle adapter supplies authority for inspection or admitted recovery.
/// Configuration belongs on stdin, not in Kubernetes command arguments.
/// Fields are crate-private to keep command construction inside the adapter.
#[doc(hidden)]
pub struct RuntimeRecoveryCommand {
    pub(crate) program: String,
    pub(crate) args: Vec<String>,
    pub(crate) input: Vec<u8>,
}

impl RuntimeRecoveryCommand {
    // formal: no decision — Construct the existing fixed Python interpreter, arguments and supplied checked input.
    pub(crate) fn python_script(script: &'static str, input: Vec<u8>) -> Self {
        Self {
            program: "/usr/bin/python3".into(),
            args: vec!["-I".into(), "-c".into(), script.into()],
            input,
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    // formal: no decision — Retain the original caller fixture command fields.
    pub fn fixture(program: String, args: Vec<String>, input: Vec<u8>) -> Self {
        Self {
            program,
            args,
            input,
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    // formal: no decision — Borrow the original test command program.
    pub fn fixture_program(&self) -> &str {
        &self.program
    }

    #[cfg(any(test, feature = "test-support"))]
    // formal: no decision — Borrow the original test command arguments.
    pub fn fixture_args(&self) -> &[String] {
        &self.args
    }

    #[cfg(any(test, feature = "test-support"))]
    // formal: no decision — Borrow the original test command input.
    pub fn fixture_input(&self) -> &[u8] {
        &self.input
    }

    #[cfg(any(test, feature = "test-support"))]
    // formal: no decision — Transfer the exact original test command input.
    pub fn fixture_into_input(self) -> Vec<u8> {
        self.input
    }
}
