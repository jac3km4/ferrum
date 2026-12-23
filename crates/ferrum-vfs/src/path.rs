//! Case-insensitive, forward-slash normalized virtual filesystem paths.

use std::fmt;
use std::path::Path;

use compact_str::CompactString;

/// Normalized ASCII-lowercased, forward-slash-delimited VFS path with no leading slash.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct NormalizedPath(CompactString);

impl NormalizedPath {
    /// Normalizes a raw path string (converting `\` to `/`, stripping leading/trailing `/`,
    /// collapsing repeated slashes, and ASCII-lowercasing).
    pub fn new(raw: &str) -> Self {
        let mut out = CompactString::with_capacity(raw.len());
        let mut prev_slash = true;
        for ch in raw.chars() {
            let normalized = if ch == '\\' {
                '/'
            } else {
                ch.to_ascii_lowercase()
            };
            if normalized == '/' {
                if !prev_slash {
                    out.push('/');
                    prev_slash = true;
                }
            } else {
                out.push(normalized);
                prev_slash = false;
            }
        }
        while out.ends_with('/') {
            out.pop();
        }
        Self(out)
    }

    /// Normalizes an OS [`Path`].
    pub fn from_os_path(path: &Path) -> Self {
        Self::new(&path.to_string_lossy())
    }

    /// Returns the full normalized string slice.
    #[inline]
    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }

    /// Returns the final path component (file name), ASCII-lowercased.
    #[inline]
    pub fn basename(&self) -> &str {
        self.0.rsplit('/').next().unwrap_or("")
    }

    /// Returns the file extension without leading dot, if present.
    #[inline]
    pub fn extension(&self) -> Option<&str> {
        let base = self.basename();
        base.rsplit_once('.').map(|(_, ext)| ext)
    }
}

impl fmt::Display for NormalizedPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl From<&str> for NormalizedPath {
    fn from(value: &str) -> Self {
        Self::new(value)
    }
}

impl From<String> for NormalizedPath {
    fn from(value: String) -> Self {
        Self::new(&value)
    }
}
