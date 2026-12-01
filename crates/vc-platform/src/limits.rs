//! Resource limits applied in the child between fork and exec (Linux).
use rustix::process::{Resource, Rlimit, getrlimit, setrlimit};

pub fn address_space(command: &mut tokio::process::Command, bytes: u64) {
    // SAFETY: the closure runs in the forked child before exec and only makes the
    // async-signal-safe getrlimit and setrlimit system calls; it allocates nothing and takes
    // no lock.
    unsafe {
        command.pre_exec(move || {
            // An unprivileged process cannot raise its hard limit: a setting above the one the
            // child inherited would make every spawn fail, so the inherited limit caps it.
            let bytes = getrlimit(Resource::As)
                .maximum
                .map_or(bytes, |hard| bytes.min(hard));
            let limit = Rlimit {
                current: Some(bytes),
                maximum: Some(bytes),
            };
            setrlimit(Resource::As, limit).map_err(std::io::Error::from)
        });
    }
}

#[cfg(test)]
mod tests {
    /// A ceiling above the hard limit this process inherited still lets the child start, under
    /// the inherited limit (an unprivileged process cannot raise it).
    #[tokio::test]
    async fn a_limit_above_the_inherited_hard_limit_is_capped_not_refused() {
        use rustix::process::{Resource, getrlimit};
        let mut command = tokio::process::Command::new("sh");
        command.args(["-c", "ulimit -H -v"]);
        // Lower the hard limit in the child of this test only, then ask for far more.
        let hard: u64 = 8 << 30;
        // SAFETY: setrlimit is async-signal-safe; nothing is allocated between fork and exec.
        unsafe {
            command.pre_exec(move || {
                rustix::process::setrlimit(
                    Resource::As,
                    rustix::process::Rlimit {
                        current: Some(hard),
                        maximum: Some(hard),
                    },
                )
                .map_err(std::io::Error::from)
            });
        }
        let inherited = getrlimit(Resource::As).maximum;
        super::address_space(&mut command, u64::MAX / 2);
        let output = command.output().await.unwrap();
        assert!(output.status.success(), "{output:?}");
        let kib = String::from_utf8(output.stdout).unwrap();
        let expected = inherited.map_or(hard, |limit| limit.min(hard)) / 1024;
        assert_eq!(kib.trim(), expected.to_string());
    }
}
