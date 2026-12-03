use super::theme::display_width;
use crossterm::event::{KeyCode, KeyModifiers};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum EditKind {
    InstanceSearch,
    RemoteSearch,
    ModLocalFilter,
    GlobalSetting(usize),
    InstanceSetting(usize),
    ImportMod,
    OfflineAccount,
    ImportPackPath,
    ImportPackId,
    NameInstance,
    CloneInstance,
    CurseKey,
    ModQuery,
    BackupWorld,
    ImportWorldZip,
    ImportWorldName,
    LocalOptiFineJar,
    ImportContentPack,
    ContentPackQuery,
    ModpackQuery,
    InstallOnlinePackId,
    LogFilter,
    ExportLogs,
    ServerName,
    ServerAddress,
    ExportDiagnosis,
    CommandPalette,
    LoaderTargetId,
    ExportLaunchScript,
    YggServer,
    YggUsername,
    YggPassword,
    RenameWorld,
    CloneWorld,
    InstanceDescription,
    GameDirAlias(usize),
    DatapackQuery,
    ExportWizardField(usize),
    ImportLauncherConfig,
    ExportLauncherConfig,
}

pub(super) struct Editor {
    pub kind: EditKind,
    pub text: String,
    pub cursor: usize,
}

impl Drop for Editor {
    fn drop(&mut self) {
        zeroize::Zeroize::zeroize(&mut self.text);
    }
}

impl Editor {
    pub fn new(kind: EditKind, text: impl Into<String>) -> Self {
        let text = text.into();
        let cursor = text.len();
        Self { kind, text, cursor }
    }

    pub fn handle_key(&mut self, code: KeyCode, modifiers: KeyModifiers) -> bool {
        let ctrl = modifiers.contains(KeyModifiers::CONTROL);
        match code {
            KeyCode::Left if !ctrl => self.move_left(),
            KeyCode::Right if !ctrl => self.move_right(),
            KeyCode::Home => self.cursor = 0,
            KeyCode::End => self.cursor = self.text.len(),
            KeyCode::Char('a') if ctrl => self.cursor = 0,
            KeyCode::Char('e') if ctrl => self.cursor = self.text.len(),
            KeyCode::Char('u') if ctrl => {
                self.text.clear();
                self.cursor = 0;
            }
            KeyCode::Char('k') if ctrl => {
                self.text.truncate(self.cursor);
            }
            KeyCode::Char('w') if ctrl => self.delete_word_back(),
            KeyCode::Backspace => self.backspace(),
            KeyCode::Delete => self.delete_at_cursor(),
            KeyCode::Char(c) if !ctrl => self.insert_char(c),
            _ => return false,
        }
        true
    }

    pub fn insert_char(&mut self, c: char) {
        self.clamp_cursor();
        self.text.insert(self.cursor, c);
        self.cursor += c.len_utf8();
    }

    pub fn backspace(&mut self) {
        self.clamp_cursor();
        if self.cursor == 0 {
            return;
        }
        if let Some((idx, _)) = self.text[..self.cursor].char_indices().next_back() {
            self.text.remove(idx);
            self.cursor = idx;
        }
    }

    pub fn delete_at_cursor(&mut self) {
        self.clamp_cursor();
        if self.cursor >= self.text.len() {
            return;
        }
        self.text.remove(self.cursor);
    }

    pub fn move_left(&mut self) {
        self.clamp_cursor();
        if self.cursor == 0 {
            return;
        }
        if let Some((idx, _)) = self.text[..self.cursor].char_indices().next_back() {
            self.cursor = idx;
        }
    }

    pub fn move_right(&mut self) {
        self.clamp_cursor();
        if self.cursor >= self.text.len() {
            return;
        }
        if let Some(ch) = self.text[self.cursor..].chars().next() {
            self.cursor += ch.len_utf8();
        }
    }

    pub fn delete_word_back(&mut self) {
        self.clamp_cursor();
        if self.cursor == 0 {
            return;
        }
        let mut idx = self.cursor;
        // Skip trailing separators
        while idx > 0 {
            let Some((prev, ch)) = self.text[..idx].char_indices().next_back() else {
                break;
            };
            if ch.is_whitespace() || matches!(ch, '/' | '\\' | ':' | '=') {
                idx = prev;
            } else {
                break;
            }
        }
        // Delete word characters
        while idx > 0 {
            let Some((prev, ch)) = self.text[..idx].char_indices().next_back() else {
                break;
            };
            if ch.is_whitespace() || matches!(ch, '/' | '\\' | ':' | '=') {
                break;
            }
            idx = prev;
        }
        self.text.drain(idx..self.cursor);
        self.cursor = idx;
    }

    fn clamp_cursor(&mut self) {
        if self.cursor > self.text.len() || !self.text.is_char_boundary(self.cursor) {
            self.cursor = self.text.len();
        }
    }

    /// Returns `(visible_slice, cursor_col_offset)` for a viewport of `width` terminal columns.
    pub fn visible_window(&self, width: u16, mask: bool) -> (String, u16) {
        let max_cols = usize::from(width.max(1));
        let display_text: String = if mask {
            "•".repeat(self.text.chars().count())
        } else {
            self.text.replace(['\n', '\r', '\t'], " ")
        };

        let cursor_char_idx = if self.cursor >= self.text.len() {
            display_text.chars().count()
        } else {
            self.text[..self.cursor].chars().count()
        };

        let chars: Vec<(char, usize)> = display_text
            .chars()
            .map(|c| (c, display_width(&c.to_string()).max(1)))
            .collect();

        let prefix_cols: usize = chars.iter().take(cursor_char_idx).map(|(_, w)| *w).sum();

        let start_char = if prefix_cols < max_cols {
            0
        } else {
            // Scroll so cursor is near the right edge
            let target_start_col = prefix_cols.saturating_sub(max_cols.saturating_sub(2));
            let mut acc = 0;
            let mut idx = 0;
            for (i, (_, w)) in chars.iter().enumerate() {
                if acc >= target_start_col {
                    idx = i;
                    break;
                }
                acc += w;
                idx = i + 1;
            }
            idx.min(cursor_char_idx)
        };

        let mut out = String::new();
        let mut used = 0;
        let mut cursor_col = 0;
        for (i, (ch, w)) in chars.iter().enumerate().skip(start_char) {
            if i == cursor_char_idx {
                cursor_col = used;
            }
            if used + w > max_cols {
                break;
            }
            out.push(*ch);
            used += w;
        }
        if cursor_char_idx >= chars.len() {
            cursor_col = used.min(max_cols);
        }
        (out, cursor_col as u16)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cursor_movement_insertion_and_word_deletion() {
        let mut ed = Editor::new(EditKind::GlobalSetting(5), "-Xmx2G -Xms1G");
        ed.handle_key(KeyCode::Home, KeyModifiers::NONE);
        assert_eq!(ed.cursor, 0);
        ed.handle_key(KeyCode::Right, KeyModifiers::NONE);
        ed.handle_key(KeyCode::Char('D'), KeyModifiers::NONE);
        assert_eq!(ed.text, "-DXmx2G -Xms1G");
        ed.handle_key(KeyCode::End, KeyModifiers::NONE);
        ed.handle_key(KeyCode::Char('w'), KeyModifiers::CONTROL);
        assert_eq!(ed.text, "-DXmx2G ");
    }

    #[test]
    fn visible_window_keeps_unicode_cursor_in_bounds() {
        let mut ed = Editor::new(EditKind::ImportPackPath, "abc中文xyz");
        let (vis, col) = ed.visible_window(7, false);
        assert!(crate::ui::theme::display_width(&vis) <= 7);
        assert!(vis.ends_with("xyz"));
        assert_eq!(col as usize, crate::ui::theme::display_width(&vis));

        ed.handle_key(KeyCode::Home, KeyModifiers::NONE);
        let (vis, col) = ed.visible_window(7, false);
        assert_eq!(vis, "abc中文");
        assert_eq!(col, 0);
    }
}
