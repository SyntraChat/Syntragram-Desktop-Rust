use std::{env, ffi::OsString, fs, io::ErrorKind, path::PathBuf};

const PATH_VAR: &str = "SYNTRAGRAM_TDJSON";
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Network {
    Production,
    Test,
}

impl Network {
    pub fn parse(mut args: impl Iterator<Item = OsString>) -> Result<Self, &'static str> {
        match (args.next(), args.next()) {
            (None, None) => Ok(Self::Production),
            (Some(flag), None) if flag == "--test-dc" => Ok(Self::Test),
            _ => Err("Usage: syntragram [--test-dc]"),
        }
    }

    pub fn storage_name(self) -> &'static str {
        match self {
            Self::Production => "syntragram",
            Self::Test => "syntragram-test-dc",
        }
    }

    pub fn is_test(self) -> bool {
        self == Self::Test
    }

    fn credential_vars(self) -> (&'static str, &'static str) {
        match self {
            Self::Production => ("SYNTRAGRAM_API_ID", "SYNTRAGRAM_API_HASH"),
            Self::Test => ("SYNTRAGRAM_TEST_API_ID", "SYNTRAGRAM_TEST_API_HASH"),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RuntimeIssue {
    MissingPath,
    RelativePath,
    MissingFile,
    Inaccessible,
    NotFile,
    #[cfg(target_os = "linux")]
    UnsafeBundle,
    #[cfg(target_os = "linux")]
    UnsafeSearchPath,
    Load,
    Interface,
    NoVersion,
    VersionMismatch,
}

impl RuntimeIssue {
    pub fn message(self) -> &'static str {
        match self {
            Self::MissingPath => {
                "Choose the full path to your trusted TDLib library or set SYNTRAGRAM_TDJSON in your launcher."
            }
            Self::RelativePath => "Enter an absolute path to the TDLib library file.",
            Self::MissingFile => {
                "The TDLib library file was not found. Check the path and any symlink target."
            }
            Self::Inaccessible => {
                "Syntragram could not access the TDLib file. Check that your user can read it."
            }
            Self::NotFile => "The TDLib path must point to a library file, not a directory.",
            #[cfg(target_os = "linux")]
            Self::UnsafeBundle => {
                "The bundled TDLib path is unsafe. Extract the complete kit to a directory you control."
            }
            #[cfg(target_os = "linux")]
            Self::UnsafeSearchPath => {
                "Remove relative or empty entries from LD_LIBRARY_PATH before using bundled TDLib."
            }
            Self::Load => {
                "TDLib could not load. Match the app architecture and install the library's native dependencies."
            }
            Self::Interface => {
                "The file lacks the TDLib JSON interface. Use the tdjson build of TDLib."
            }
            Self::NoVersion => {
                "The library did not report its TDLib version. Rebuild or replace tdjson with the supported release."
            }
            Self::VersionMismatch => {
                "Incompatible TDLib version. Choose the TDLib 1.8.72 JSON library."
            }
        }
    }
}

pub fn runtime_path(override_path: &str) -> Result<PathBuf, RuntimeIssue> {
    let explicit = resolve_runtime(override_path, env::var_os(PATH_VAR));
    #[cfg(target_os = "linux")]
    if explicit == Err(RuntimeIssue::MissingPath) {
        let executable = env::current_exe().map_err(|_| RuntimeIssue::Inaccessible)?;
        return bundled_runtime(&executable, env::var_os("LD_LIBRARY_PATH").as_deref());
    }
    explicit
}

#[cfg(target_os = "linux")]
fn bundled_runtime(
    executable: &std::path::Path,
    linker_path: Option<&std::ffi::OsStr>,
) -> Result<PathBuf, RuntimeIssue> {
    use std::os::unix::{ffi::OsStrExt, fs::MetadataExt};

    let executable = executable
        .canonicalize()
        .map_err(|_| RuntimeIssue::Inaccessible)?;
    let root = executable.parent().ok_or(RuntimeIssue::UnsafeBundle)?;
    let directory = root.join("lib");
    let library = directory.join("libtdjson.so");
    let metadata = |path: &std::path::Path| {
        fs::symlink_metadata(path).map_err(|error| match error.kind() {
            ErrorKind::NotFound => RuntimeIssue::MissingPath,
            _ => RuntimeIssue::Inaccessible,
        })
    };

    let library_info = metadata(&library)?;
    let binary_info = metadata(&executable)?;
    let root_info = metadata(root)?;
    let directory_info = metadata(&directory)?;
    let owner = binary_info.uid();
    if !library_info.is_file()
        || !directory_info.is_dir()
        || !root_info.is_dir()
        || [library_info, binary_info, directory_info, root_info]
            .iter()
            .any(|info| info.uid() != owner || info.mode() & 0o022 != 0)
    {
        return Err(RuntimeIssue::UnsafeBundle);
    }

    // The ELF loader accepts both delimiters and treats an empty component as cwd.
    if linker_path.is_some_and(|path| {
        let value = path.as_bytes();
        !value.is_empty()
            && value
                .split(|byte| matches!(byte, b':' | b';'))
                .any(|component| !component.starts_with(b"/"))
    }) {
        return Err(RuntimeIssue::UnsafeSearchPath);
    }
    Ok(library)
}

fn resolve_runtime(
    override_path: &str,
    launch_path: Option<OsString>,
) -> Result<PathBuf, RuntimeIssue> {
    let path = if override_path.is_empty() {
        launch_path
            .filter(|value| !value.is_empty())
            .ok_or(RuntimeIssue::MissingPath)?
            .into()
    } else {
        PathBuf::from(override_path)
    };
    if !path.is_absolute() {
        return Err(RuntimeIssue::RelativePath);
    }
    let classify = |error: std::io::Error| match error.kind() {
        ErrorKind::NotFound => RuntimeIssue::MissingFile,
        _ => RuntimeIssue::Inaccessible,
    };
    let path = path.canonicalize().map_err(classify)?;
    if !fs::metadata(&path).map_err(classify)?.is_file() {
        return Err(RuntimeIssue::NotFile);
    }
    Ok(path)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CredentialIssue {
    Missing,
    Invalid,
}

pub struct Credentials {
    pub id: Result<i32, CredentialIssue>,
    pub hash: Result<String, CredentialIssue>,
}

impl Credentials {
    pub fn from_launcher(network: Network) -> Self {
        Self::from_lookup(network, |name| env::var_os(name))
    }

    fn from_lookup(network: Network, lookup: impl Fn(&str) -> Option<OsString>) -> Self {
        let (id, hash) = network.credential_vars();
        Self::parse(lookup(id), lookup(hash))
    }

    fn parse(id: Option<OsString>, hash: Option<OsString>) -> Self {
        let id = launch_value(id).and_then(|value| {
            if !value.bytes().all(|byte| byte.is_ascii_digit()) {
                return Err(CredentialIssue::Invalid);
            }
            value
                .parse::<i32>()
                .ok()
                .filter(|id| *id > 0)
                .ok_or(CredentialIssue::Invalid)
        });
        let hash = launch_value(hash).and_then(|hash| {
            if hash.len() == 32 && hash.bytes().all(|byte| byte.is_ascii_hexdigit()) {
                Ok(hash)
            } else {
                Err(CredentialIssue::Invalid)
            }
        });
        Self { id, hash }
    }

    pub fn labels(&self, network: Network) -> (String, String) {
        let (id, hash) = network.credential_vars();
        (
            match self.id {
                Ok(_) => "API ID configured".into(),
                Err(CredentialIssue::Missing) => format!("API ID missing. Set {id} and relaunch."),
                Err(CredentialIssue::Invalid) => {
                    format!("API ID invalid. Use a positive decimal {id} and relaunch.")
                }
            },
            match self.hash {
                Ok(_) => "API hash configured".into(),
                Err(CredentialIssue::Missing) => {
                    format!("API hash missing. Set {hash} and relaunch.")
                }
                Err(CredentialIssue::Invalid) => {
                    format!("API hash invalid. Use a 32-character hexadecimal {hash} and relaunch.")
                }
            },
        )
    }

    pub fn required(self) -> Result<(i32, String), &'static str> {
        match (self.id, self.hash) {
            (Ok(id), Ok(hash)) => Ok((id, hash)),
            _ => Err("API credentials need attention. See the launcher checks below."),
        }
    }
}

fn launch_value(value: Option<OsString>) -> Result<String, CredentialIssue> {
    let value = value
        .filter(|value| !value.is_empty())
        .ok_or(CredentialIssue::Missing)?;
    value.into_string().map_err(|_| CredentialIssue::Invalid)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_mode_is_explicit_and_rejects_unknown_arguments() {
        let parse = |args: &[&str]| Network::parse(args.iter().map(OsString::from));
        assert_eq!(parse(&[]), Ok(Network::Production));
        assert_eq!(parse(&["--test-dc"]), Ok(Network::Test));
        assert!(parse(&["--testdc"]).is_err());
        assert!(parse(&["--test-dc", "--test-dc"]).is_err());
    }

    #[test]
    fn credentials_do_not_fall_back_between_networks() {
        let production = |var: &str| match var {
            "SYNTRAGRAM_API_ID" => Some("17".into()),
            "SYNTRAGRAM_API_HASH" => Some("a".repeat(32).into()),
            _ => None,
        };
        let test = Credentials::from_lookup(Network::Test, production);
        let labels = test.labels(Network::Test);
        assert!(labels.0.contains("SYNTRAGRAM_TEST_API_ID"));
        assert!(labels.1.contains("SYNTRAGRAM_TEST_API_HASH"));
        assert!(test.required().is_err());
        let test_only = |var: &str| match var {
            "SYNTRAGRAM_TEST_API_ID" => Some("43".into()),
            "SYNTRAGRAM_TEST_API_HASH" => Some("b".repeat(32).into()),
            _ => None,
        };
        assert!(
            Credentials::from_lookup(Network::Production, test_only)
                .required()
                .is_err()
        );
        assert_eq!(
            Credentials::from_lookup(Network::Test, test_only)
                .required()
                .unwrap()
                .0,
            43
        );
        assert_eq!(
            Credentials::from_lookup(Network::Production, production)
                .required()
                .unwrap()
                .0,
            17
        );
    }

    #[test]
    fn override_wins_and_directory_or_unresolved_path_is_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let launch = dir.path().join("launcher-library");
        fs::write(&launch, b"synthetic").unwrap();
        let chosen = dir.path().join("chosen library");
        fs::write(&chosen, b"synthetic").unwrap();
        assert_eq!(resolve_runtime("", None), Err(RuntimeIssue::MissingPath));
        assert_eq!(
            resolve_runtime("relative", Some(launch.clone().into())),
            Err(RuntimeIssue::RelativePath)
        );
        assert_eq!(
            resolve_runtime("", Some(launch.clone().into())).unwrap(),
            launch.canonicalize().unwrap()
        );
        assert_eq!(
            resolve_runtime(chosen.to_str().unwrap(), Some(launch.into())).unwrap(),
            chosen.canonicalize().unwrap()
        );
        assert_eq!(
            resolve_runtime(dir.path().to_str().unwrap(), None),
            Err(RuntimeIssue::NotFile)
        );
        assert_eq!(
            resolve_runtime(dir.path().join("none").to_str().unwrap(), None),
            Err(RuntimeIssue::MissingFile)
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn bundled_runtime_is_executable_relative_and_rejects_unsafe_paths() {
        use std::os::unix::fs::{PermissionsExt, symlink};

        let kit = tempfile::tempdir().unwrap();
        let elsewhere = tempfile::tempdir().unwrap();
        let decoy = elsewhere.path().join("libtdjson.so");
        fs::write(&decoy, b"synthetic decoy").unwrap();
        let executable = kit.path().join("syntragram");
        fs::write(&executable, b"synthetic executable").unwrap();
        assert_eq!(
            bundled_runtime(&executable, None),
            Err(RuntimeIssue::MissingPath)
        );

        let directory = kit.path().join("lib");
        fs::create_dir(&directory).unwrap();
        let runtime = directory.join("libtdjson.so");
        symlink(&decoy, &runtime).unwrap();
        assert_eq!(
            bundled_runtime(&executable, None),
            Err(RuntimeIssue::UnsafeBundle)
        );
        fs::remove_file(&runtime).unwrap();

        fs::write(&runtime, b"synthetic library").unwrap();
        fs::set_permissions(&runtime, fs::Permissions::from_mode(0o666)).unwrap();
        assert_eq!(
            bundled_runtime(&executable, None),
            Err(RuntimeIssue::UnsafeBundle)
        );
        fs::set_permissions(&runtime, fs::Permissions::from_mode(0o644)).unwrap();
        assert_eq!(bundled_runtime(&executable, None).unwrap(), runtime);
        assert_eq!(
            bundled_runtime(&executable, Some("/usr/lib:/lib".as_ref())).unwrap(),
            runtime
        );
        for unsafe_search in [".", "/usr/lib:", "/usr/lib;.", ":/usr/lib"] {
            assert_eq!(
                bundled_runtime(&executable, Some(unsafe_search.as_ref())),
                Err(RuntimeIssue::UnsafeSearchPath),
            );
        }

        fs::remove_file(runtime).unwrap();
        fs::remove_dir(&directory).unwrap();
        symlink(elsewhere.path(), directory).unwrap();
        assert_eq!(
            bundled_runtime(&executable, None),
            Err(RuntimeIssue::UnsafeBundle)
        );
    }

    #[test]
    fn launcher_credentials_are_checked_independently_and_never_echoed() {
        let valid = Credentials::parse(Some("17".into()), Some("a".repeat(32).into()));
        assert_eq!(
            valid.labels(Network::Production),
            ("API ID configured".into(), "API hash configured".into())
        );
        assert_eq!(valid.required().unwrap().0, 17);

        let malformed =
            Credentials::parse(Some("2147483648".into()), Some("fixture-sensitive".into()));
        assert_eq!(malformed.id, Err(CredentialIssue::Invalid));
        assert_eq!(malformed.hash, Err(CredentialIssue::Invalid));
        assert!(
            !malformed
                .labels(Network::Production)
                .1
                .contains("fixture-sensitive")
        );
        assert!(malformed.required().is_err());

        let mixed = Credentials::parse(None, Some("B".repeat(32).into()));
        assert_eq!(mixed.id, Err(CredentialIssue::Missing));
        assert_eq!(mixed.labels(Network::Production).1, "API hash configured");
        for invalid in ["+1", "0", "-1", " 17", "17 "] {
            assert_eq!(
                Credentials::parse(Some(invalid.into()), None).id,
                Err(CredentialIssue::Invalid)
            );
        }
    }
}
