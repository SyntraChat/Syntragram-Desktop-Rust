use crate::setup::Network;
use base64::prelude::*;
use std::{
    fs::{self, File, OpenOptions},
    io,
    path::{Path, PathBuf},
};

pub const LIMIT: usize = 24;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Mode {
    Open,
    Create,
}

#[derive(Default)]
pub enum Startup {
    #[default]
    Temporary,
    TemporaryQr,
    Profile {
        alias: String,
        key: String,
        mode: Mode,
    },
}

impl Startup {
    pub fn named(
        alias: &str,
        key: &str,
        confirm_key: &str,
        mode: Mode,
    ) -> Result<Self, &'static str> {
        let alias = alias.trim();
        let key = key.trim();
        if !valid_alias(alias) {
            return Err(
                "Enter a profile name with 2–24 lowercase letters, numbers or hyphens. Start with a letter.",
            );
        }
        if key.is_empty() {
            return Err(match mode {
                Mode::Open => "Enter the original key from your password manager or secure backup.",
                Mode::Create => {
                    "Enter a new random 32-byte key in base64 and save it before creating the profile."
                }
            });
        }
        if !valid_key(key) {
            return Err("Use the standard base64 form of a 32-byte key, including its final =.");
        }
        if mode == Mode::Create && key != confirm_key.trim() {
            return Err("Re-enter the same saved key in both fields before creating the profile.");
        }
        Ok(Self::Profile {
            alias: alias.into(),
            key: key.into(),
            mode,
        })
    }
}

pub fn valid_alias(alias: &str) -> bool {
    (2..=24).contains(&alias.len())
        && alias.as_bytes()[0].is_ascii_lowercase()
        && alias
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !alias.ends_with('-')
        && !matches!(
            alias,
            "con"
                | "prn"
                | "aux"
                | "nul"
                | "com1"
                | "com2"
                | "com3"
                | "com4"
                | "com5"
                | "com6"
                | "com7"
                | "com8"
                | "com9"
                | "lpt1"
                | "lpt2"
                | "lpt3"
                | "lpt4"
                | "lpt5"
                | "lpt6"
                | "lpt7"
                | "lpt8"
                | "lpt9"
        )
}

pub fn valid_key(key: &str) -> bool {
    let mut bytes = [0u8; 33];
    let valid = key.len() == 44 && BASE64_STANDARD.decode_slice(key, &mut bytes) == Ok(32);
    bytes.fill(0);
    valid
}

fn base(network: Network) -> Option<PathBuf> {
    Some(
        crate::storage::file_path(network)?
            .parent()?
            .join("profiles"),
    )
}

pub fn directory(network: Network, alias: &str) -> Option<PathBuf> {
    if !valid_alias(alias) {
        return None;
    }
    let root = base(network)?;
    let profile = root.join(alias);
    check_private_directory(&root).ok()?;
    check_private_directory(&profile).ok()?;
    Some(profile)
}

pub fn list(network: Network) -> Vec<String> {
    base(network).map(|path| list_at(&path)).unwrap_or_default()
}

fn list_at(base: &Path) -> Vec<String> {
    if fs::symlink_metadata(base).is_ok_and(|metadata| metadata.is_dir()) {
        let mut profiles: Vec<_> = fs::read_dir(base)
            .into_iter()
            .flatten()
            .filter_map(Result::ok)
            .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
            .filter_map(|entry| entry.file_name().into_string().ok())
            .filter(|name| valid_alias(name))
            .take(LIMIT)
            .collect();
        profiles.sort_unstable();
        profiles
    } else {
        Vec::new()
    }
}

fn create_private_directory(path: &Path) -> io::Result<()> {
    let builder = fs::DirBuilder::new();
    #[cfg(unix)]
    let builder = {
        use std::os::unix::fs::DirBuilderExt;
        let mut builder = builder;
        builder.mode(0o700);
        builder
    };
    builder.create(path)
}

fn ensure_profiles_directory(path: &Path) -> io::Result<()> {
    if let Err(error) = create_private_directory(path)
        && error.kind() != io::ErrorKind::AlreadyExists
    {
        return Err(error);
    }
    check_private_directory(path)
}

fn check_private_directory(path: &Path) -> io::Result<()> {
    let metadata = fs::symlink_metadata(path)?;
    if !metadata.is_dir() {
        return Err(io::Error::other("expected a private directory"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if metadata.permissions().mode() & 0o077 != 0 {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "profile directory must be private",
            ));
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
        if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(io::Error::other("profile directory must not be a junction"));
        }
    }
    Ok(())
}

pub struct Profile {
    pub database: PathBuf,
    _lock: File,
}

impl Profile {
    pub fn open(network: Network, alias: &str, mode: Mode) -> Result<Self, &'static str> {
        let base = base(network)
            .ok_or("Profile storage is unavailable. Check the local data directory.")?;
        if mode == Mode::Create {
            let parent = base.parent().ok_or("Profile storage is unavailable.")?;
            fs::create_dir_all(parent)
                .map_err(|_| "Could not create the Syntragram data directory.")?;
        }
        Self::open_at(&base, alias, mode)
    }

    fn open_at(base: &Path, alias: &str, mode: Mode) -> Result<Self, &'static str> {
        if !valid_alias(alias) {
            return Err("Use a profile name such as personal or work-team.");
        }
        let profile = base.join(alias);
        let database = profile.join("tdlib");
        match mode {
            Mode::Create => {
                ensure_profiles_directory(base)
                    .map_err(|_| "The profiles directory is unavailable or is not private.")?;
                if list_at(base).len() >= LIMIT {
                    return Err("This installation supports up to 24 profiles.");
                }
                match create_private_directory(&profile) {
                    Ok(()) => {}
                    Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                        return Err(
                            "This profile name already exists. Use Open saved with its original key, or choose a new name.",
                        );
                    }
                    Err(_) => return Err("Could not create a new private profile directory."),
                }
                check_private_directory(&profile)
                    .map_err(|_| "Could not verify the new profile directory.")?;
                create_private_directory(&database).map_err(|_| "Profile setup did not finish. Its directory was preserved. Use a different name for a new profile.")?;
            }
            Mode::Open => {
                for path in [base, profile.as_path()] {
                    check_private_directory(path).map_err(|error| {
                        if error.kind() == io::ErrorKind::NotFound {
                            "No saved profile with that name on this network. Check the name or select New profile."
                        } else {
                            "The saved profile directory is unavailable or unsafe. Check storage and preserve the original files."
                        }
                    })?;
                }
            }
        }
        check_private_directory(&database).map_err(|_| {
            "The saved Telegram database directory is missing or unsafe. Keep the profile intact and check your backup."
        })?;
        let path = profile.join("session.lock");
        let mut opts = OpenOptions::new();
        opts.read(true).write(true).create(true).truncate(false);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600)
                .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            opts.custom_flags(0x0020_0000); // FILE_FLAG_OPEN_REPARSE_POINT
        }
        if let Ok(metadata) = fs::symlink_metadata(&path) {
            check_lock_file(&metadata)?;
        }
        let lock = opts
            .open(path)
            .map_err(|_| "Could not open the profile lock.")?;
        check_lock_file(
            &lock
                .metadata()
                .map_err(|_| "Could not inspect the profile lock.")?,
        )?;
        lock.try_lock()
            .map_err(|_| "That profile is already open. Close the other session and try again.")?;
        Ok(Self {
            database,
            _lock: lock,
        })
    }
}

fn check_lock_file(metadata: &fs::Metadata) -> Result<(), &'static str> {
    if !metadata.is_file() {
        return Err("The profile lock path is not a regular file.");
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if metadata.file_attributes() & 0x0400 != 0 {
            return Err("The profile lock path points to a reparse point.");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn isolates_profiles_and_locks_the_same_profile() {
        let root = tempfile::tempdir().unwrap();
        let base = root.path().join("profiles");
        let a = Profile::open_at(&base, "personal", Mode::Create).unwrap();
        let b = Profile::open_at(&base, "work", Mode::Create).unwrap();
        assert_ne!(a.database, b.database);
        assert_eq!(list_at(&base), ["personal", "work"]);
        assert!(Profile::open_at(&base, "personal", Mode::Open).is_err());
        drop(a);
        assert!(Profile::open_at(&base, "personal", Mode::Open).is_ok());
    }

    #[test]
    fn validates_profile_aliases_and_32_byte_keys() {
        for bad in ["..", "hello/world", "Work", "con", "work-", "a", "ひら"] {
            assert!(!valid_alias(bad));
        }
        assert!(valid_alias("work-2"));
        assert!(valid_key(&BASE64_STANDARD.encode([3_u8; 32])));
        assert!(!valid_key(&BASE64_STANDARD.encode([3_u8; 31])));
        assert!(!valid_key("not a key"));
    }

    #[test]
    fn open_does_not_create_paths_and_create_does_not_reuse_an_alias() {
        let root = tempfile::tempdir().unwrap();
        let base = root.path().join("profiles");
        assert!(Profile::open_at(&base, "personal", Mode::Open).is_err());
        assert!(!base.exists());
        let created = Profile::open_at(&base, "personal", Mode::Create).unwrap();
        let marker = created.database.join("synthetic-state");
        fs::write(&marker, b"preserve").unwrap();
        drop(created);
        assert!(
            Profile::open_at(&base, "personal", Mode::Create)
                .err()
                .unwrap()
                .contains("already exists")
        );
        assert_eq!(fs::read(&marker).unwrap(), b"preserve");
        let opened = Profile::open_at(&base, "personal", Mode::Open).unwrap();
        assert_eq!(opened.database, marker.parent().unwrap());
        drop(opened);

        fs::create_dir(base.join("incomplete")).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(base.join("incomplete"), fs::Permissions::from_mode(0o700))
                .unwrap();
        }
        assert!(
            Profile::open_at(&base, "incomplete", Mode::Open)
                .err()
                .unwrap()
                .contains("database directory")
        );
        assert!(!base.join("incomplete/tdlib").exists());
    }

    #[test]
    fn named_setup_requires_a_key_and_confirms_new_keys_only() {
        let key = BASE64_STANDARD.encode([9; 32]);
        assert!(
            Startup::named("personal", "", "", Mode::Open)
                .err()
                .unwrap()
                .contains("original key")
        );
        assert!(Startup::named("personal", "invalid", "", Mode::Open).is_err());
        assert!(Startup::named("personal", &key, "", Mode::Create).is_err());
        assert!(matches!(
            Startup::named("personal", &key, &key, Mode::Create),
            Ok(Startup::Profile {
                mode: Mode::Create,
                ..
            })
        ));
        assert!(matches!(
            Startup::named("personal", &format!("{key}\n"), "", Mode::Open),
            Ok(Startup::Profile {
                mode: Mode::Open,
                ..
            })
        ));
    }

    #[cfg(unix)]
    #[test]
    fn rejects_linked_database_directories() {
        use std::os::unix::fs::symlink;
        let root = tempfile::tempdir().unwrap();
        let base = root.path().join("profiles");
        let p = Profile::open_at(&base, "work", Mode::Create).unwrap();
        drop(p);
        fs::remove_dir(base.join("work/tdlib")).unwrap();
        symlink(root.path(), base.join("work/tdlib")).unwrap();
        assert!(Profile::open_at(&base, "work", Mode::Open).is_err());
    }
}
