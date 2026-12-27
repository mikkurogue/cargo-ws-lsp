//! Byte offset <-> LSP position conversion.

use tower_lsp_server::ls_types::Position;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Encoding {
    Utf8,
    Utf16,
}

#[derive(Debug, Clone)]
pub struct LineIndex {
    /// Byte offset of the start of every line.
    starts: Vec<usize>,
    len: usize,
}

impl LineIndex {
    pub fn new(text: &str) -> Self {
        let mut starts = vec![0];
        starts.extend(text.match_indices('\n').map(|(i, _)| i + 1));
        Self {
            starts,
            len: text.len(),
        }
    }

    pub fn line_of(&self, offset: usize) -> usize {
        match self.starts.binary_search(&offset) {
            Ok(l) => l,
            Err(l) => l - 1,
        }
    }

    pub fn line_start(&self, line: usize) -> usize {
        self.starts.get(line).copied().unwrap_or(self.len)
    }

    /// End of the line's content (before `\r\n` / `\n`).
    pub fn line_end(&self, text: &str, line: usize) -> usize {
        let mut end = self.starts.get(line + 1).map(|s| s - 1).unwrap_or(self.len);
        if end > self.line_start(line) && text.as_bytes().get(end - 1) == Some(&b'\r') {
            end -= 1;
        }
        end
    }

    pub fn line_text<'a>(&self, text: &'a str, line: usize) -> &'a str {
        &text[self.line_start(line)..self.line_end(text, line)]
    }

    #[cfg(test)]
    pub fn line_count(&self) -> usize {
        self.starts.len()
    }

    pub fn position(&self, text: &str, offset: usize, enc: Encoding) -> Position {
        let offset = offset.min(self.len);
        let line = self.line_of(offset);
        let start = self.line_start(line);
        let col = match enc {
            Encoding::Utf8 => offset - start,
            Encoding::Utf16 => text[start..offset].encode_utf16().count(),
        };
        Position::new(line as u32, col as u32)
    }

    pub fn offset(&self, text: &str, pos: Position, enc: Encoding) -> usize {
        let line = pos.line as usize;
        if line >= self.starts.len() {
            return self.len;
        }
        let start = self.line_start(line);
        let end = self.line_end(text, line);
        let line_text = &text[start..end];
        let col = pos.character as usize;
        match enc {
            Encoding::Utf8 => {
                let mut c = col.min(line_text.len());
                while !line_text.is_char_boundary(c) {
                    c -= 1;
                }
                start + c
            }
            Encoding::Utf16 => {
                let mut units = 0;
                for (i, ch) in line_text.char_indices() {
                    if units >= col {
                        return start + i;
                    }
                    units += ch.len_utf16();
                }
                end
            }
        }
    }

    pub fn range(
        &self,
        text: &str,
        span: std::ops::Range<usize>,
        enc: Encoding,
    ) -> tower_lsp_server::ls_types::Range {
        tower_lsp_server::ls_types::Range::new(
            self.position(text, span.start, enc),
            self.position(text, span.end, enc),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip() {
        let text = "a = 1\r\nbé = \"😀x\"\nlast";
        let idx = LineIndex::new(text);
        assert_eq!(idx.line_count(), 3);
        assert_eq!(idx.line_text(text, 0), "a = 1");
        assert_eq!(idx.line_text(text, 1), "bé = \"😀x\"");
        let x = text.find('x').unwrap();
        let p = idx.position(text, x, Encoding::Utf16);
        assert_eq!(p, Position::new(1, 8));
        assert_eq!(idx.offset(text, p, Encoding::Utf16), x);
        let p8 = idx.position(text, x, Encoding::Utf8);
        assert_eq!(idx.offset(text, p8, Encoding::Utf8), x);
    }
}
