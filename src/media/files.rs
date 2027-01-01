use std::io;
use std::path::{Path, PathBuf};

const EXTENSIONS: [&str; 9] = [
    "mp3", "flac", "wav", "ogg", "oga", "opus", "m4a", "mp4", "aac",
];

/// The files to play, in order. A folder stands for the music files anywhere
/// inside it, sorted by path with numbers in numeric order. A file is taken as
/// it is, whatever its name. Folders that cannot be read are returned as well.
pub fn collect(paths: &[PathBuf]) -> (Vec<PathBuf>, Vec<(PathBuf, io::Error)>) {
    let mut files = Vec::new();
    let mut failures = Vec::new();
    for path in paths {
        if path.is_dir() {
            let mut found = Vec::new();
            walk(path, &mut found, &mut failures);
            found.sort_by_cached_key(|file| sort_key(file));
            files.append(&mut found);
        } else {
            match path.metadata() {
                Ok(_) => files.push(path.clone()),
                Err(error) => failures.push((path.clone(), error)),
            }
        }
    }
    (files, failures)
}

fn walk(folder: &Path, files: &mut Vec<PathBuf>, failures: &mut Vec<(PathBuf, io::Error)>) {
    let entries = match folder.read_dir() {
        Ok(entries) => entries,
        Err(error) => return failures.push((folder.to_owned(), error)),
    };
    for entry in entries {
        match entry.and_then(|entry| Ok((entry.file_type()?, entry))) {
            Ok((_, entry)) if entry.file_name().as_encoded_bytes().starts_with(b".") => {}
            // Links to folders are not followed, so the walk always ends.
            Ok((kind, entry)) if kind.is_dir() => walk(&entry.path(), files, failures),
            Ok((_, entry)) if is_music(&entry.path()) => files.push(entry.path()),
            Ok(_) => {}
            Err(error) => failures.push((folder.to_owned(), error)),
        }
    }
}

fn is_music(path: &Path) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| EXTENSIONS.iter().any(|e| e.eq_ignore_ascii_case(extension)))
        && path.is_file()
}

/// Each part of the path in lower case, with its numbers padded to equal width.
fn sort_key(path: &Path) -> Vec<String> {
    let part = |part: &std::ffi::OsStr| {
        let mut key = String::new();
        let mut digits = String::new();
        for c in part.to_string_lossy().to_lowercase().chars().chain(['\0']) {
            if c.is_ascii_digit() {
                digits.push(c);
                continue;
            }
            if !digits.is_empty() {
                key.push_str(&format!("{digits:0>20}"));
                digits.clear();
            }
            key.push(c);
        }
        key
    };
    path.iter().map(part).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_is_played_in_natural_order_without_other_files() {
        let root = std::env::temp_dir().join(format!("ad-hoc-tunes-files-{}", std::process::id()));
        let names = [
            "Album/CD 10/1.ogg",
            "Album/CD 2/1.ogg",
            "Album/10 b.FLAC",
            "Album/2 a.mp3",
            "Album/cover.jpg",
            "Album/._2 a.mp3",
            "album 2.wav",
        ];
        for name in names {
            let path = root.join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, "").unwrap();
        }
        #[cfg(unix)]
        std::os::unix::fs::symlink(&root, root.join("Album/loop")).unwrap();
        let missing = root.join("missing.mp3");
        let (files, failures) = collect(&[root.join("Album/cover.jpg"), root.clone(), missing]);
        std::fs::remove_dir_all(&root).unwrap();

        let relative: Vec<_> = files
            .iter()
            .map(|file| file.strip_prefix(&root).unwrap().to_str().unwrap())
            .map(|file| file.replace('\\', "/"))
            .collect();
        assert_eq!(
            relative,
            [
                "Album/cover.jpg",
                "Album/2 a.mp3",
                "Album/10 b.FLAC",
                "Album/CD 2/1.ogg",
                "Album/CD 10/1.ogg",
                "album 2.wav",
            ]
        );
        assert_eq!(failures.len(), 1);
    }
}
