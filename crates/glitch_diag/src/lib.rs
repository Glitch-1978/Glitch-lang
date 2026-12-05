//! Source management, spans, and compiler diagnostics.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

pub type FileId = u32;

/// A byte range inside one source file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Span {
    pub file: FileId,
    pub start: u32,
    pub end: u32,
}

impl Span {
    pub const fn new(file: FileId, start: u32, end: u32) -> Self {
        Self { file, start, end }
    }

    pub const fn empty(file: FileId, at: u32) -> Self {
        Self {
            file,
            start: at,
            end: at,
        }
    }

    pub fn merge(self, other: Span) -> Span {
        debug_assert_eq!(self.file, other.file);
        Span {
            file: self.file,
            start: self.start.min(other.start),
            end: self.end.max(other.end),
        }
    }

    pub fn is_empty(self) -> bool {
        self.start >= self.end
    }
}

#[derive(Debug, Clone)]
pub struct SourceFile {
    pub path: PathBuf,
    pub text: String,
    line_starts: Vec<u32>,
}

impl SourceFile {
    fn new(path: PathBuf, text: String) -> Self {
        let mut line_starts = vec![0u32];
        for (i, b) in text.bytes().enumerate() {
            if b == b'\n' {
                line_starts.push((i + 1) as u32);
            }
        }
        Self {
            path,
            text,
            line_starts,
        }
    }

    pub fn line_col(&self, offset: u32) -> (usize, usize) {
        let offset = (offset as usize).min(self.text.len());
        let line = match self.line_starts.binary_search(&(offset as u32)) {
            Ok(i) => i,
            Err(i) => i.saturating_sub(1),
        };
        let start = self.line_starts[line] as usize;
        let col = self.text[start..offset].chars().count() + 1;
        (line + 1, col)
    }

    pub fn line_text(&self, line: usize) -> &str {
        let start = self.line_starts[line - 1] as usize;
        let end = self
            .line_starts
            .get(line)
            .map(|&v| v as usize)
            .unwrap_or(self.text.len());
        self.text[start..end].trim_end_matches(['\n', '\r'])
    }

    pub fn line_count(&self) -> usize {
        self.line_starts.len()
    }
}

#[derive(Debug, Default)]
pub struct SourceMap {
    files: Vec<SourceFile>,
}

impl SourceMap {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn add_file(&mut self, path: impl Into<PathBuf>, text: impl Into<String>) -> FileId {
        let id = self.files.len() as FileId;
        self.files.push(SourceFile::new(path.into(), text.into()));
        id
    }

    pub fn file(&self, id: FileId) -> &SourceFile {
        &self.files[id as usize]
    }

    pub fn files(&self) -> impl Iterator<Item = (FileId, &SourceFile)> {
        self.files
            .iter()
            .enumerate()
            .map(|(id, f)| (id as FileId, f))
    }

    pub fn span_text(&self, span: Span) -> &str {
        let file = self.file(span.file);
        let start = (span.start as usize).min(file.text.len());
        let end = (span.end as usize).min(file.text.len());
        if start > end {
            ""
        } else {
            &file.text[start..end]
        }
    }

    pub fn render(&self, diagnostic: &Diagnostic) -> String {
        let mut out = String::new();
        let sev = match diagnostic.severity {
            Severity::Error => "error",
            Severity::Warning => "warning",
            Severity::Note => "note",
        };
        let _ = writeln!(out, "{}[{}]: {}", sev, diagnostic.code, diagnostic.message);

        if let Some(span) = diagnostic.span {
            let file = self.file(span.file);
            let (line, col) = file.line_col(span.start);
            let _ = writeln!(
                out,
                "  --> {}:{}:{}",
                file.path.display(),
                line,
                col
            );
            let text = file.line_text(line);
            let line_no = line.to_string();
            let _ = writeln!(out, "   |");
            let _ = writeln!(out, "{:>3} | {}", line_no, text);

            let (_, end_col) = file.line_col(span.end.max(span.start));
            let width = if span.end > span.start && end_col > col {
                end_col - col
            } else {
                1
            };
            let mut caret = String::new();
            for ch in text.chars().take(col.saturating_sub(1)) {
                caret.push(if ch == '\t' { '\t' } else { ' ' });
            }
            caret.push('^');
            for _ in 1..width {
                caret.push('~');
            }
            let _ = writeln!(out, "   | {}{}", caret, "");
        }

        for note in &diagnostic.notes {
            let _ = writeln!(out, "  = note: {}", note);
        }
        out
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Severity {
    Error,
    Warning,
    Note,
}

#[derive(Debug, Clone)]
pub struct Diagnostic {
    pub severity: Severity,
    pub code: &'static str,
    pub message: String,
    pub span: Option<Span>,
    pub notes: Vec<String>,
}

impl Diagnostic {
    pub fn error(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            severity: Severity::Error,
            code,
            message: message.into(),
            span: None,
            notes: Vec::new(),
        }
    }

    pub fn warning(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            severity: Severity::Warning,
            code,
            message: message.into(),
            span: None,
            notes: Vec::new(),
        }
    }

    pub fn with_span(mut self, span: Span) -> Self {
        self.span = Some(span);
        self
    }

    pub fn with_note(mut self, note: impl Into<String>) -> Self {
        self.notes.push(note.into());
        self
    }

    pub fn is_error(&self) -> bool {
        self.severity == Severity::Error
    }
}

pub fn validate_glitch_path(path: &Path) -> Result<(), String> {
    match path.extension().and_then(|e| e.to_str()) {
        Some("👾") => Ok(()),
        _ => Err(format!(
            "`{}` is not a Glitch source file; expected the `.👾` extension",
            path.display()
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_and_column_are_one_based() {
        let mut map = SourceMap::new();
        let id = map.add_file("x.👾", "abc\ndef\n");
        let file = map.file(id);
        assert_eq!(file.line_col(0), (1, 1));
        assert_eq!(file.line_col(4), (2, 1));
        assert_eq!(file.line_col(6), (2, 3));
    }

    #[test]
    fn rejects_wrong_extension() {
        assert!(validate_glitch_path(Path::new("main.glitch")).is_err());
        assert!(validate_glitch_path(Path::new("main.👾")).is_ok());
    }
}
