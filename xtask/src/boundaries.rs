//! Textual check of the module dependency rules in docs/ARCHITECTURE.md. It
//! catches ordinary mistakes; it does not parse Rust.

use std::io;
use std::path::Path;

struct Layer {
    name: &'static str,
    may_use: &'static [&'static str],
    forbidden: &'static [&'static str],
}

const LAYERS: &[Layer] = &[
    Layer {
        name: "domain",
        may_use: &["domain"],
        forbidden: &[
            "std::fs",
            "std::net",
            "std::io",
            "std::process",
            "std::thread",
        ],
    },
    Layer {
        name: "audio",
        may_use: &["audio", "domain"],
        forbidden: &[
            "std::fs",
            "std::net",
            "std::io",
            "std::process",
            "Mutex",
            "RwLock",
            "println!",
        ],
    },
    Layer {
        name: "control",
        may_use: &["control", "domain"],
        forbidden: &[
            "std::fs",
            "std::net",
            "std::io",
            "std::process",
            "std::thread",
        ],
    },
    Layer {
        name: "stream",
        may_use: &["stream", "audio", "domain"],
        forbidden: &[],
    },
    Layer {
        name: "discovery",
        may_use: &["discovery"],
        forbidden: &["println!"],
    },
    Layer {
        name: "sonos",
        may_use: &["sonos", "discovery", "stream", "domain"],
        forbidden: &["println!"],
    },
    Layer {
        name: "media",
        may_use: &["media", "audio", "domain"],
        forbidden: &["std::net", "println!"],
    },
    Layer {
        name: "capture",
        may_use: &[
            "capture", "pulse", "winaudio", "macaudio", "audio", "domain",
        ],
        forbidden: &["std::net", "println!"],
    },
    Layer {
        name: "output",
        may_use: &["output", "pulse", "winaudio", "macaudio", "audio", "domain"],
        forbidden: &["std::net", "std::fs", "println!"],
    },
    Layer {
        name: "pulse",
        may_use: &["pulse", "audio"],
        forbidden: &["std::net", "println!"],
    },
    Layer {
        name: "winaudio",
        may_use: &["winaudio", "audio", "domain"],
        forbidden: &["std::net", "println!"],
    },
    Layer {
        name: "macaudio",
        may_use: &["macaudio", "audio", "domain"],
        forbidden: &["std::net", "println!"],
    },
    Layer {
        name: "cast",
        may_use: &["cast", "sonos", "stream"],
        forbidden: &["println!"],
    },
    Layer {
        name: "player",
        may_use: &[
            "player", "cast", "control", "media", "output", "stream", "audio", "domain",
        ],
        forbidden: &["println!"],
    },
    Layer {
        name: "visual",
        may_use: &["visual", "audio", "domain"],
        forbidden: &[
            "std::fs",
            "std::net",
            "std::io",
            "std::process",
            "std::thread",
        ],
    },
    Layer {
        name: "wallpaper",
        may_use: &["wallpaper", "visual"],
        forbidden: &[
            "std::fs",
            "std::net",
            "std::io",
            "std::process",
            "std::thread",
        ],
    },
    Layer {
        name: "detour",
        may_use: &["detour", "pulse", "winaudio", "macaudio", "audio", "domain"],
        forbidden: &["std::net", "println!"],
    },
    Layer {
        name: "config",
        may_use: &["config", "visual", "wallpaper"],
        forbidden: &["std::net", "println!"],
    },
    Layer {
        name: "tui",
        may_use: &[
            "tui",
            "config",
            "detour",
            "system_stream",
            "visual",
            "wallpaper",
            "player",
            "capture",
            "output",
            "cast",
            "media",
            "sonos",
            "discovery",
            "audio",
            "domain",
        ],
        forbidden: &["println!"],
    },
    Layer {
        name: "system_stream",
        may_use: &[
            "system_stream",
            "capture",
            "cast",
            "stream",
            "audio",
            "domain",
        ],
        forbidden: &["println!"],
    },
    Layer {
        name: "tone_stream",
        may_use: &[
            "tone_stream",
            "cast",
            "stream",
            "test_tone",
            "audio",
            "domain",
        ],
        forbidden: &["println!"],
    },
    Layer {
        name: "test_tone",
        may_use: &["test_tone", "stream", "audio", "domain"],
        forbidden: &[],
    },
];

/// Compose the layers, so they may use all of them.
const ROOTS: &[&str] = &["lib", "main"];

pub fn violations(src: &Path) -> io::Result<Vec<String>> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(src)? {
        let path = entry?.path();
        let name = path.file_stem().unwrap_or_default().to_string_lossy();
        if ROOTS.contains(&name.as_ref()) {
            continue;
        }
        match LAYERS.iter().find(|layer| layer.name == name) {
            Some(layer) => scan(&path, layer, &mut found)?,
            None => found.push(format!("{name}: no dependency rule for this module")),
        }
    }
    found.sort();
    Ok(found)
}

fn scan(path: &Path, layer: &Layer, found: &mut Vec<String>) -> io::Result<()> {
    if path.is_dir() {
        for entry in std::fs::read_dir(path)? {
            scan(&entry?.path(), layer, found)?;
        }
        return Ok(());
    }
    for (index, line) in std::fs::read_to_string(path)?.lines().enumerate() {
        for problem in problems(line, layer) {
            found.push(format!("{}:{}: {problem}", path.display(), index + 1));
        }
    }
    Ok(())
}

fn problems(line: &str, layer: &Layer) -> Vec<String> {
    let mut found = Vec::new();
    for (_, rest) in line
        .match_indices("crate::")
        .map(|(at, m)| line.split_at(at + m.len()))
    {
        let target: String = rest
            .chars()
            .take_while(|c| c.is_alphanumeric() || *c == '_')
            .collect();
        if target.is_empty() {
            found.push("write one `crate::module` path per `use`".into());
        } else if !layer.may_use.contains(&target.as_str()) {
            found.push(format!("{} must not use {target}", layer.name));
        }
    }
    for token in layer.forbidden {
        if line.contains(token) {
            found.push(format!("{} must not use {token}", layer.name));
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn audio(line: &str) -> usize {
        let layer = LAYERS.iter().find(|l| l.name == "audio").unwrap();
        problems(line, layer).len()
    }

    #[test]
    fn rejects_forbidden_dependencies_and_accepts_allowed_ones() {
        assert_eq!(audio("use crate::domain::SampleRate;"), 0);
        assert_eq!(audio("use crate::stream::wav_header;"), 1);
        assert_eq!(audio("use crate::{domain, stream};"), 1);
        assert_eq!(audio("let x: std::sync::Mutex<u8>;"), 1);
    }

    #[test]
    fn unlisted_module_is_reported() {
        let dir = std::env::temp_dir().join(format!("boundaries-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("surprise.rs"), "").unwrap();
        let found = violations(&dir);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(found.unwrap().len(), 1);
    }
}
