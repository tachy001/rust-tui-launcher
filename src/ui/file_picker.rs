use std::{
    fs,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::ui) enum FilePickPurpose {
    ImportModpack,
    ImportMod,
    ImportContentPack,
    ImportSchematic,
    ImportWorldZip,
    LocalOptiFineJar,
    BindAccountSkin,
    ImportAccounts,
    ImportDatapack(String),
    SelectGameDir,
}

impl FilePickPurpose {
    pub fn title(&self) -> &'static str {
        match self {
            Self::ImportModpack => "选择整合包文件 (.mrpack / .zip)",
            Self::ImportMod => "选择 Mod 文件 (.jar / .litemod / .zip)",
            Self::ImportContentPack => "选择资源包或光影包 (.zip)",
            Self::ImportSchematic => "选择原理图文件 (.litematic / .schem / .nbt)",
            Self::ImportWorldZip => "选择存档压缩包 (.zip)",
            Self::LocalOptiFineJar => "选择本地 OptiFine 安装包 (.jar)",
            Self::BindAccountSkin => "选择皮肤图片 (.png)",
            Self::ImportAccounts => "选择外部启动器账户文件 (accounts.json)",
            Self::ImportDatapack(_) => "选择数据包文件 (.zip)",
            Self::SelectGameDir => "选择 .minecraft 游戏目录（按 Space 选定当前目录）",
        }
    }

    pub fn extensions(&self) -> &'static [&'static str] {
        match self {
            Self::ImportModpack => &["mrpack", "zip"],
            Self::ImportMod => &["jar", "litemod", "zip"],
            Self::ImportContentPack | Self::ImportWorldZip | Self::ImportDatapack(_) => &["zip"],
            Self::ImportSchematic => &["litematic", "schem", "schematic", "nbt"],
            Self::LocalOptiFineJar => &["jar"],
            Self::BindAccountSkin => &["png"],
            Self::ImportAccounts => &["json"],
            Self::SelectGameDir => &[],
        }
    }
}

#[derive(Clone, Debug)]
pub(in crate::ui) struct FileEntry {
    pub name: String,
    pub path: PathBuf,
    pub is_dir: bool,
    pub size: u64,
}

pub(in crate::ui) struct FilePickerModal {
    pub purpose: FilePickPurpose,
    pub current_dir: PathBuf,
    pub bookmarks: Vec<(&'static str, PathBuf)>,
    pub entries: Vec<FileEntry>,
    pub selected: usize,
    pub filter: String,
}

impl FilePickerModal {
    pub fn open(purpose: FilePickPurpose, game_dir: &Path) -> Self {
        let mut bookmarks = Vec::new();
        if let Some(home) = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME")) {
            let h = PathBuf::from(home);
            let dl = h.join("Downloads");
            if dl.is_dir() {
                bookmarks.push(("下载", dl));
            }
            let desk = h.join("Desktop");
            if desk.is_dir() {
                bookmarks.push(("桌面", desk));
            }
        }
        if let Ok(cwd) = std::env::current_dir() {
            bookmarks.push(("工作目录", cwd));
        }
        if game_dir.is_dir() {
            bookmarks.push(("游戏目录", game_dir.to_path_buf()));
        }
        let start = bookmarks
            .first()
            .map(|(_, p)| p.clone())
            .unwrap_or_else(|| PathBuf::from("."));
        let mut modal = Self {
            purpose,
            current_dir: start,
            bookmarks,
            entries: Vec::new(),
            selected: 0,
            filter: String::new(),
        };
        modal.reload();
        modal
    }

    pub fn reload(&mut self) {
        self.entries.clear();
        let exts = self.purpose.extensions();
        if let Ok(rd) = fs::read_dir(&self.current_dir) {
            let mut dirs = Vec::new();
            let mut files = Vec::new();
            for item in rd.flatten() {
                let path = item.path();
                let Ok(meta) = fs::symlink_metadata(&path) else {
                    continue;
                };
                if meta.file_type().is_symlink() {
                    continue;
                }
                let name = item.file_name().to_string_lossy().to_string();
                if meta.is_dir() {
                    dirs.push(FileEntry {
                        name,
                        path,
                        is_dir: true,
                        size: 0,
                    });
                } else if meta.is_file() {
                    let ext = path
                        .extension()
                        .and_then(|e| e.to_str())
                        .unwrap_or("")
                        .to_ascii_lowercase();
                    if exts.contains(&ext.as_str()) {
                        files.push(FileEntry {
                            name,
                            path,
                            is_dir: false,
                            size: meta.len(),
                        });
                    }
                }
            }
            dirs.sort_by_key(|a| a.name.to_lowercase());
            files.sort_by_key(|a| a.name.to_lowercase());
            self.entries.extend(dirs);
            self.entries.extend(files);
        }
        self.selected = 0;
    }

    pub fn visible_entries(&self) -> Vec<&FileEntry> {
        let q = self.filter.to_lowercase();
        self.entries
            .iter()
            .filter(|e| q.is_empty() || e.name.to_lowercase().contains(&q))
            .collect()
    }

    pub fn go_parent(&mut self) {
        if let Some(parent) = self.current_dir.parent() {
            self.current_dir = parent.to_path_buf();
            self.filter.clear();
            self.reload();
        }
    }

    pub fn next_bookmark(&mut self) {
        if self.bookmarks.is_empty() {
            return;
        }
        let idx = self
            .bookmarks
            .iter()
            .position(|(_, p)| p == &self.current_dir)
            .map(|i| (i + 1) % self.bookmarks.len())
            .unwrap_or(0);
        self.current_dir = self.bookmarks[idx].1.clone();
        self.filter.clear();
        self.reload();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_entries_by_extension_and_query() {
        let ws = crate::test_support::Workspace::new();
        fs::create_dir_all(ws.path.join("subdir")).unwrap();
        fs::write(ws.path.join("sodium.jar"), b"jar").unwrap();
        fs::write(ws.path.join("notes.txt"), b"txt").unwrap();
        let mut picker = FilePickerModal::open(FilePickPurpose::ImportMod, &ws.path);
        picker.current_dir = ws.path.clone();
        picker.reload();
        let names: Vec<_> = picker
            .visible_entries()
            .into_iter()
            .map(|e| e.name.as_str())
            .collect();
        assert_eq!(names, ["subdir", "sodium.jar"]);
        picker.filter = "sod".into();
        assert_eq!(picker.visible_entries().len(), 1);
    }
}
