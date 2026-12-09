//! A file being edited: its text, where it lives on disk, and how it was
//! encoded there so that saving writes it back the same way.

use crate::rope::Rope;
use std::borrow::Cow;
use std::fs::{self, File};
use std::io::{self, BufWriter, Write};
use std::ops::Range;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Encoding {
    Utf8,
    /// UTF-8 with a byte order mark at the start of the file.
    Utf8Bom,
    /// One byte per character. Used for files that are not valid UTF-8, since
    /// it can hold any byte and so never changes a file it cannot understand.
    Latin1,
}

impl Encoding {
    pub fn label(self) -> &'static str {
        match self {
            Encoding::Utf8 => "UTF-8",
            Encoding::Utf8Bom => "UTF-8 BOM",
            Encoding::Latin1 => "Latin-1",
        }
    }
}

const BOM: [u8; 3] = [0xEF, 0xBB, 0xBF];

pub struct Document {
    pub text: Rope,
    pub path: Option<PathBuf>,
    pub encoding: Encoding,
    /// The file uses CR LF line ends. In memory every line ends with a single
    /// `\n`; the CRs are put back when saving.
    pub crlf: bool,
    /// The text differs from what was last saved, or from what was opened.
    pub modified: bool,
    /// The path did not exist when opened; the file appears on first save.
    pub is_new: bool,
    /// Copies left by saves that died part-way have been cleared away.
    swept: bool,
    /// A number for the text as it is now. Every change gives the text a
    /// number never used before; undo and redo put an earlier text back
    /// together with its number. Equal numbers mean equal texts.
    version: u64,
    /// The highest number given out so far.
    newest: u64,
    /// The number of the text that was opened or last saved.
    saved: u64,
}

impl Document {
    pub fn empty() -> Document {
        Document {
            text: Rope::new(),
            path: None,
            encoding: Encoding::Utf8,
            crlf: false,
            modified: false,
            is_new: true,
            swept: false,
            version: 0,
            newest: 0,
            saved: 0,
        }
    }

    pub fn from_bytes(bytes: Vec<u8>) -> Document {
        let (mut text, encoding) = match String::from_utf8(bytes) {
            Ok(mut text) => {
                if text.as_bytes().starts_with(&BOM) {
                    text.drain(..BOM.len());
                    (text, Encoding::Utf8Bom)
                } else {
                    (text, Encoding::Utf8)
                }
            }
            Err(e) => (
                e.as_bytes().iter().map(|&b| b as char).collect(),
                Encoding::Latin1,
            ),
        };

        // Only a file whose line ends are all CR LF is treated as such. One
        // with mixed ends keeps its CRs as ordinary characters, so saving
        // never rewrites line ends the user did not touch.
        let bytes = text.as_bytes();
        let (mut crlf, mut other) = (0usize, 0usize);
        for (i, &b) in bytes.iter().enumerate() {
            match b {
                b'\n' if i > 0 && bytes[i - 1] == b'\r' => crlf += 1,
                b'\n' => other += 1,
                b'\r' if bytes.get(i + 1) != Some(&b'\n') => other += 1,
                _ => {}
            }
        }
        let crlf = crlf > 0 && other == 0;
        if crlf {
            text = text.replace("\r\n", "\n");
        }
        Document {
            text: Rope::from_text(&text),
            path: None,
            encoding,
            crlf,
            modified: false,
            is_new: false,
            swept: false,
            version: 0,
            newest: 0,
            saved: 0,
        }
    }

    /// Opens `path`. A path that does not exist yet gives an empty document
    /// that will be written there on save. Anything that cannot be edited as
    /// text is refused, with the reason in words fit for the status line.
    pub fn open(path: &Path) -> Result<Document, String> {
        Document::load(path, true)
    }

    /// Opens a file that is expected to be there, such as one picked from a
    /// list. If it has gone in the meantime that is an error like any
    /// other, where `open` would start a new file of that name.
    pub fn open_existing(path: &Path) -> Result<Document, String> {
        Document::load(path, false)
    }

    fn load(path: &Path, may_be_new: bool) -> Result<Document, String> {
        let gone = || "it is no longer there".to_string();
        let mut doc = match fs::metadata(path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound && may_be_new => Document::empty(),
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Err(gone()),
            Err(e) => return Err(reason(&e)),
            Ok(meta) if meta.is_dir() => return Err("it is a folder, not a file".to_string()),
            // Devices and pipes can block forever or never end.
            Ok(meta) if !meta.is_file() => return Err("it is not a regular file".to_string()),
            Ok(_) => {
                let bytes = fs::read(path).map_err(|e| match e.kind() {
                    io::ErrorKind::PermissionDenied => {
                        "you have no permission to read it".to_string()
                    }
                    // Gone between being looked at and being read.
                    io::ErrorKind::NotFound => gone(),
                    _ => reason(&e),
                })?;
                if bytes.starts_with(&[0xFF, 0xFE]) || bytes.starts_with(&[0xFE, 0xFF]) {
                    return Err("it is UTF-16 text, which minicode cannot read yet".to_string());
                }
                // Text never holds a zero byte; programs, pictures and archives do.
                if bytes.contains(&0) {
                    return Err("it is a binary file, not text".to_string());
                }
                Document::from_bytes(bytes)
            }
        };
        doc.path = Some(path.to_path_buf());
        Ok(doc)
    }

    pub fn name(&self) -> String {
        match &self.path {
            Some(path) => path
                .file_name()
                .unwrap_or(path.as_os_str())
                .to_string_lossy()
                .into_owned(),
            None => "untitled".to_string(),
        }
    }

    pub fn line_end_label(&self) -> &'static str {
        if self.crlf { "CRLF" } else { "LF" }
    }

    /// Puts `text` in place of the whole text, as an edit like any
    /// other: what replacing every hit of a search comes to.
    pub fn set_text(&mut self, text: Rope) {
        self.text = text;
        self.newest += 1;
        self.version = self.newest;
        self.modified = true;
    }

    /// Where the text changes a piece at a time: replaces `range` with
    /// `text`.
    pub fn replace(&mut self, range: Range<usize>, text: &str) {
        if range.is_empty() && text.is_empty() {
            return;
        }
        self.text.delete(range.clone());
        self.text.insert(range.start, text);
        self.newest += 1;
        self.version = self.newest;
        self.modified = true;
    }

    /// The number of the text as it is now; see the `version` field.
    pub fn version(&self) -> u64 {
        self.version
    }

    /// The text is the one that was opened or last saved.
    pub fn is_as_saved(&self) -> bool {
        self.version == self.saved
    }

    /// Puts back a text this document held before, with the number it had
    /// then: what undo and redo do. The document counts as modified unless
    /// that text is the one last saved.
    pub fn restore(&mut self, text: Rope, version: u64) {
        self.text = text;
        self.version = version;
        self.modified = !self.is_as_saved();
    }

    /// Makes typed or pasted text fit the document: line ends become `\n`,
    /// and in a Latin-1 file characters it cannot hold become `?`.
    pub fn clean_input<'a>(&self, text: &'a str) -> Cow<'a, str> {
        let latin1 = self.encoding == Encoding::Latin1;
        if !text.contains('\r') && !(latin1 && text.chars().any(|c| c as u32 > 0xFF)) {
            return Cow::Borrowed(text);
        }
        let mut out = text.replace("\r\n", "\n").replace('\r', "\n");
        if latin1 {
            out = out
                .chars()
                .map(|c| if c as u32 > 0xFF { '?' } else { c })
                .collect();
        }
        Cow::Owned(out)
    }

    /// Writes the document in its on-disk form. Returns the number of bytes.
    pub fn write_to(&self, out: &mut impl Write) -> io::Result<u64> {
        let mut written = 0u64;
        if self.encoding == Encoding::Utf8Bom {
            out.write_all(&BOM)?;
            written += BOM.len() as u64;
        }
        let mut buf: Vec<u8> = Vec::new();
        for chunk in self.text.chunks(0..self.text.len()) {
            let chunk: Cow<str> = if self.crlf {
                Cow::Owned(chunk.replace('\n', "\r\n"))
            } else {
                Cow::Borrowed(chunk)
            };
            let bytes = if self.encoding == Encoding::Latin1 {
                buf.clear();
                buf.extend(chunk.chars().map(|c| {
                    if c as u32 > 0xFF {
                        b'?'
                    } else {
                        c as u32 as u8
                    }
                }));
                &buf[..]
            } else {
                chunk.as_bytes()
            };
            out.write_all(bytes)?;
            written += bytes.len() as u64;
        }
        Ok(written)
    }

    /// Saves to the document's path, replacing the file in one step (see
    /// `replace_file`). On failure the document stays modified and the error
    /// says why in words fit for the status line.
    pub fn save(&mut self) -> Result<u64, String> {
        let path = self.path.clone().ok_or("this text has no file name")?;
        let written = replace_file(&path, |file| self.write_file(file))?;
        self.modified = false;
        self.saved = self.version;
        self.is_new = false;
        if !self.swept {
            self.swept = true;
            remove_leftovers(&resolve(&path));
        }
        Ok(written)
    }

    /// Saves to `path`, which becomes the document's file. On failure the
    /// document keeps the file it had, or none.
    pub fn save_as(&mut self, path: &Path) -> Result<u64, String> {
        let old_path = self.path.replace(path.to_path_buf());
        let old_swept = std::mem::take(&mut self.swept);
        let result = self.save();
        if result.is_err() {
            self.path = old_path;
            self.swept = old_swept;
        }
        result
    }

    /// Whether `path` names the file this document is saved to, however it
    /// is written: relative or absolute, or through a symlink.
    pub fn is_at(&self, path: &Path) -> bool {
        self.path
            .as_ref()
            .is_some_and(|own| identity(own) == identity(path))
    }

    /// The file this document is saved to, spelled the one way that every
    /// path to it comes down to.
    pub fn real_path(&self) -> Option<PathBuf> {
        self.path.as_deref().map(identity)
    }

    /// Why a save would fail right now for a reason already plain to see: a
    /// new file whose folder does not exist. `None` when nothing is known.
    pub fn unsavable(&self) -> Option<String> {
        let path = self.path.as_ref().filter(|_| self.is_new)?;
        let target = resolve(path);
        let folder = parent_of(&target);
        (!target.exists() && !folder.is_dir())
            .then(|| format!("{} does not exist", folder_words(path, folder)))
    }

    fn write_file(&self, file: File) -> io::Result<u64> {
        let mut out = BufWriter::with_capacity(1 << 16, file);
        let written = self.write_to(&mut out)?;
        out.flush()?;
        out.get_ref().sync_all()?;
        Ok(written)
    }
}

/// An error from the system in plain words, without the error number.
pub fn reason(error: &io::Error) -> String {
    let text = error.to_string();
    match text.find(" (os error") {
        Some(cut) => text[..cut].to_string(),
        None => text,
    }
}

fn parent_of(path: &Path) -> &Path {
    path.parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
}

/// How to refer to `folder`, the real folder of the file at `path`, in a
/// message: the way the user wrote it when that names the same place.
fn folder_words(path: &Path, folder: &Path) -> String {
    let typed = parent_of(path);
    let same = typed == folder || fs::canonicalize(typed).is_ok_and(|real| real == folder);
    match (
        same,
        path.parent().is_some_and(|p| p.as_os_str().is_empty()),
    ) {
        (true, true) => "the current folder".to_string(),
        (true, false) => format!("the folder {}", typed.display()),
        (false, _) => format!("the folder {}", folder.display()),
    }
}

/// Removes copies left beside `target` by saves that died part-way. Called
/// after a save has succeeded, when they are certainly out of date. A copy
/// that belongs to a minicode still running is left alone.
fn remove_leftovers(target: &Path) {
    // Without /proc there is no telling which copies are still in use.
    if !Path::new("/proc/self").exists() {
        return;
    }
    let Some(name) = target.file_name().and_then(|n| n.to_str()) else {
        return;
    };
    let prefix = format!(".{name}.minicode-");
    let Ok(entries) = fs::read_dir(parent_of(target)) else {
        return;
    };
    for entry in entries.flatten() {
        let file_name = entry.file_name();
        let owner = file_name
            .to_str()
            .and_then(|n| n.strip_prefix(&prefix)?.strip_suffix(".tmp"));
        if let Some(pid) = owner
            && !pid.is_empty()
            && pid.bytes().all(|b| b.is_ascii_digit())
            && !Path::new("/proc").join(pid).exists()
        {
            let _ = fs::remove_file(entry.path());
        }
    }
}

/// Where a save to `path` really goes: through symlinks, including one whose
/// target does not exist yet.
fn resolve(path: &Path) -> PathBuf {
    let mut current = path.to_path_buf();
    for _ in 0..16 {
        if let Ok(real) = fs::canonicalize(&current) {
            return real;
        }
        match fs::read_link(&current) {
            Ok(to) => current = current.parent().unwrap_or(Path::new("")).join(to),
            Err(_) => break,
        }
    }
    current
}

/// One spelling for every path that leads to the same file, whether or not
/// the file exists yet.
fn identity(path: &Path) -> PathBuf {
    let target = resolve(path);
    if target.exists() {
        return target;
    }
    match (fs::canonicalize(parent_of(&target)), target.file_name()) {
        (Ok(folder), Some(name)) => folder.join(name),
        _ => target,
    }
}

/// Replaces the file at `path` with what `write` puts into the file it is
/// given, all or nothing: the new contents go to a temporary file in the same
/// folder, which takes the place of the old file in a single step only once it
/// is complete and on disk. If anything fails, or the program dies part-way,
/// the old file is untouched. The file is never written in place, so a folder
/// that does not allow new files cannot be saved into.
pub fn replace_file(
    path: &Path,
    write: impl FnOnce(File) -> io::Result<u64>,
) -> Result<u64, String> {
    let target = resolve(path);
    let name = target
        .file_name()
        .ok_or("it is not a file path")?
        .to_string_lossy()
        .into_owned();
    let folder = parent_of(&target);

    let old = match fs::metadata(&target) {
        Ok(meta) if meta.is_dir() => return Err("it is a folder".to_string()),
        Ok(meta) if !meta.is_file() => return Err("it is not a regular file".to_string()),
        Ok(meta) => {
            // Replacing a file needs only the folder's permission, so ask for
            // the file's own: a file we may not write must stay as it is.
            if let Err(e) = fs::OpenOptions::new().write(true).open(&target) {
                return Err(match e.kind() {
                    io::ErrorKind::PermissionDenied if meta.permissions().readonly() => {
                        "the file is read-only".to_string()
                    }
                    io::ErrorKind::PermissionDenied => {
                        "you have no permission to change the file".to_string()
                    }
                    _ => reason(&e),
                });
            }
            Some(meta)
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            if !folder.is_dir() {
                return Err(format!("{} does not exist", folder_words(path, folder)));
            }
            None
        }
        Err(e) => return Err(reason(&e)),
    };

    let temp = folder.join(format!(".{name}.minicode-{}.tmp", std::process::id()));
    // Until it has the old file's permissions the copy is readable by us alone.
    let mode = if old.is_some() { 0o600 } else { 0o666 };
    let file = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(mode)
        .open(&temp)
        .map_err(|e| match e.kind() {
            io::ErrorKind::PermissionDenied => format!(
                "{} does not allow new files, which saving needs",
                folder_words(path, folder)
            ),
            _ => reason(&e),
        })?;
    let result = write(file).and_then(|written| {
        if let Some(meta) = &old {
            fs::set_permissions(&temp, meta.permissions())?;
        }
        fs::rename(&temp, &target)?;
        Ok(written)
    });
    match result {
        Ok(written) => {
            // Make the swap itself survive a power cut.
            if let Ok(dir) = File::open(folder) {
                let _ = dir.sync_all();
            }
            Ok(written)
        }
        Err(e) => {
            let _ = fs::remove_file(&temp);
            Err(reason(&e))
        }
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// A fresh, empty folder under `scratch/` for one test, removed on drop.
    pub struct TestDir(pub PathBuf);

    impl TestDir {
        pub fn new(name: &str) -> TestDir {
            let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("scratch")
                .join(format!("test-{name}"));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            TestDir(dir)
        }

        pub fn file(&self, name: &str) -> PathBuf {
            self.0.join(name)
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn bytes_out(doc: &Document) -> Vec<u8> {
        let mut out = Vec::new();
        let n = doc.write_to(&mut out).unwrap();
        assert_eq!(n as usize, out.len());
        out
    }

    #[test]
    fn files_are_written_back_byte_for_byte() {
        let cases: [&[u8]; 9] = [
            b"",
            b"plain\ntext\n",
            b"no final newline",
            b"dos\r\nfile\r\n",
            b"mixed\r\nends\nhere\rtoo",
            "café → 𝄞\n".as_bytes(),
            b"\xEF\xBB\xBFwith bom\r\n",
            b"latin1 caf\xE9\r\nline\r\n",
            b"\xEF\xBB\xBFbom then bad utf8 \xFF\n",
        ];
        for case in cases {
            let doc = Document::from_bytes(case.to_vec());
            assert_eq!(bytes_out(&doc), case, "{:?}", String::from_utf8_lossy(case));
            assert!(!doc.modified);
        }
    }

    #[test]
    fn encoding_and_line_ends_are_detected() {
        let doc = Document::from_bytes(b"a\r\nb\r\n".to_vec());
        assert!(doc.crlf);
        assert_eq!(doc.text.to_string(), "a\nb\n");
        assert_eq!(doc.text.line_count(), 3);

        let doc = Document::from_bytes(b"a\r\nb\n".to_vec());
        assert!(!doc.crlf);
        assert_eq!(doc.text.to_string(), "a\r\nb\n");

        let doc = Document::from_bytes(b"\xEF\xBB\xBFhi".to_vec());
        assert_eq!(doc.encoding, Encoding::Utf8Bom);
        assert_eq!(doc.text.to_string(), "hi");

        let doc = Document::from_bytes(b"caf\xE9".to_vec());
        assert_eq!(doc.encoding, Encoding::Latin1);
        assert_eq!(doc.text.to_string(), "café");
    }

    #[test]
    fn edits_in_a_crlf_file_keep_crlf_line_ends() {
        let mut doc = Document::from_bytes(b"one\r\ntwo\r\n".to_vec());
        doc.replace(3..3, "\nnew");
        assert!(doc.modified);
        assert_eq!(bytes_out(&doc), b"one\r\nnew\r\ntwo\r\n");
    }

    #[test]
    fn input_is_cleaned_to_fit_the_document() {
        let doc = Document::from_bytes(b"x".to_vec());
        assert_eq!(doc.clean_input("a\r\nb\rc\n"), "a\nb\nc\n");
        assert_eq!(doc.clean_input("→"), "→");
        let latin = Document::from_bytes(b"\xE9".to_vec());
        assert_eq!(latin.clean_input("é→\r\n"), "é?\n");
    }

    #[test]
    fn save_replaces_the_file_and_leaves_no_temporary_file() {
        let dir = TestDir::new("save");
        let path = dir.file("notes.txt");
        fs::write(&path, "old contents\n").unwrap();

        let mut doc = Document::open(&path).unwrap();
        doc.replace(0..3, "new");
        assert!(doc.modified);
        let written = doc.save().unwrap();
        assert!(!doc.modified);
        assert_eq!(fs::read_to_string(&path).unwrap(), "new contents\n");
        assert_eq!(written, 13);
        let names: Vec<_> = fs::read_dir(&dir.0)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names, ["notes.txt"]);
    }

    #[test]
    fn save_keeps_permissions_and_follows_symlinks() {
        use std::os::unix::fs::PermissionsExt;
        let dir = TestDir::new("save-link");
        let real = dir.file("real.sh");
        let link = dir.file("link.sh");
        fs::write(&real, "#!/bin/sh\n").unwrap();
        fs::set_permissions(&real, fs::Permissions::from_mode(0o750)).unwrap();
        std::os::unix::fs::symlink(&real, &link).unwrap();

        let mut doc = Document::open(&link).unwrap();
        let end = doc.text.len();
        doc.replace(end..end, "echo hi\n");
        doc.save().unwrap();
        assert!(
            fs::symlink_metadata(&link)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert_eq!(fs::read_to_string(&real).unwrap(), "#!/bin/sh\necho hi\n");
        assert_eq!(
            fs::metadata(&real).unwrap().permissions().mode() & 0o777,
            0o750
        );
    }

    fn names(dir: &TestDir) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(&dir.0)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    fn set_mode(path: &Path, mode: u32) {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    }

    #[test]
    fn a_read_only_file_is_not_replaced_and_the_edits_are_kept() {
        let dir = TestDir::new("save-readonly");
        let path = dir.file("locked.txt");
        fs::write(&path, "keep me\n").unwrap();
        set_mode(&path, 0o444);

        let mut doc = Document::open(&path).unwrap();
        doc.replace(0..4, "lose");
        assert_eq!(doc.save().unwrap_err(), "the file is read-only");
        assert!(doc.modified);
        assert_eq!(doc.text.to_string(), "lose me\n");
        assert_eq!(fs::read_to_string(&path).unwrap(), "keep me\n");
        assert_eq!(names(&dir), ["locked.txt"]);

        // Once the file allows it, the same edits save.
        set_mode(&path, 0o644);
        doc.save().unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "lose me\n");
    }

    #[test]
    fn a_missing_folder_is_named_and_saving_works_once_it_exists() {
        let dir = TestDir::new("save-nofolder");
        let folder = dir.file("not-yet");
        let mut doc = Document::open(&folder.join("file.txt")).unwrap();
        assert!(doc.is_new);
        doc.replace(0..0, "text\n");
        let error = doc.save().unwrap_err();
        assert_eq!(
            error,
            format!("the folder {} does not exist", folder.display())
        );
        assert!(doc.modified && doc.is_new);
        assert_eq!(names(&dir), [] as [&str; 0]);

        fs::create_dir(&folder).unwrap();
        doc.save().unwrap();
        assert!(!doc.modified);
        assert_eq!(
            fs::read_to_string(folder.join("file.txt")).unwrap(),
            "text\n"
        );
    }

    #[test]
    fn a_save_that_fails_part_way_leaves_the_old_file_whole() {
        let dir = TestDir::new("save-partway");
        let path = dir.file("data.txt");
        fs::write(&path, "the old contents\n").unwrap();

        // The disk fills up after half of the new contents are written.
        let error = replace_file(&path, |mut file| {
            file.write_all(b"half of the new")?;
            file.sync_all()?;
            Err(io::Error::from_raw_os_error(28))
        })
        .unwrap_err();
        assert_eq!(error, "No space left on device");
        assert_eq!(fs::read_to_string(&path).unwrap(), "the old contents\n");
        assert_eq!(names(&dir), ["data.txt"]);

        // The program dies at that point instead: the half-written copy is
        // left behind under its own name and the file is still whole.
        let died = std::panic::catch_unwind(|| {
            let _ = replace_file(&path, |mut file| {
                file.write_all(b"half of the new").unwrap();
                std::mem::forget(file);
                panic!("killed part-way");
            });
        });
        assert!(died.is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "the old contents\n");
        let left = names(&dir);
        assert_eq!(left.len(), 2);
        assert!(left[0].starts_with(".data.txt.minicode-") && left[0].ends_with(".tmp"));

        // The next save is not disturbed by the leftover.
        let mut doc = Document::open(&path).unwrap();
        doc.replace(0..7, "the new");
        doc.save().unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "the new contents\n");
    }

    #[test]
    fn leftovers_of_dead_saves_are_cleared_by_the_next_save() {
        let dir = TestDir::new("save-leftovers");
        let path = dir.file("data.txt");
        fs::write(&path, "old\n").unwrap();
        // Process numbers stop far below this one; number 1 is always running.
        fs::write(dir.file(".data.txt.minicode-999999999.tmp"), "half").unwrap();
        fs::write(dir.file(".data.txt.minicode-1.tmp"), "in use").unwrap();
        fs::write(dir.file(".other.txt.minicode-999999999.tmp"), "not ours").unwrap();
        fs::write(dir.file(".data.txt.minicode-notes.tmp"), "not ours").unwrap();

        let mut doc = Document::open(&path).unwrap();
        assert_eq!(names(&dir).len(), 5, "opening removes nothing");
        doc.replace(0..3, "new");
        doc.save().unwrap();
        assert_eq!(
            names(&dir),
            [
                ".data.txt.minicode-1.tmp",
                ".data.txt.minicode-notes.tmp",
                ".other.txt.minicode-999999999.tmp",
                "data.txt"
            ]
        );
    }

    #[test]
    fn messages_name_the_folder_as_it_was_written() {
        let here = Path::new(env!("CARGO_MANIFEST_DIR"));
        assert_eq!(
            folder_words(Path::new("src/main.rs"), &here.join("src")),
            "the folder src"
        );
        assert_eq!(
            folder_words(Path::new("Cargo.toml"), here),
            "the current folder"
        );
        assert_eq!(
            folder_words(Path::new("gone/x.txt"), Path::new("gone")),
            "the folder gone"
        );
        assert_eq!(
            folder_words(Path::new("x.txt"), Path::new("/elsewhere")),
            "the folder /elsewhere"
        );

        let doc = Document::open(Path::new("no-such-folder/file.txt")).unwrap();
        assert_eq!(
            doc.unsavable().as_deref(),
            Some("the folder no-such-folder does not exist")
        );
        assert_eq!(
            Document::open(Path::new("no-such-file.txt"))
                .unwrap()
                .unsavable(),
            None
        );
        assert_eq!(
            Document::open(Path::new("Cargo.toml")).unwrap().unsavable(),
            None
        );
        assert_eq!(Document::empty().unsavable(), None);
    }

    #[test]
    fn a_folder_that_allows_no_new_files_is_not_saved_into() {
        let dir = TestDir::new("save-lockedfolder");
        let folder = dir.file("locked");
        fs::create_dir(&folder).unwrap();
        let path = folder.join("file.txt");
        fs::write(&path, "old\n").unwrap();
        set_mode(&folder, 0o555);

        let mut doc = Document::open(&path).unwrap();
        doc.replace(0..3, "new");
        let error = doc.save().unwrap_err();
        set_mode(&folder, 0o755);
        assert_eq!(
            error,
            format!(
                "the folder {} does not allow new files, which saving needs",
                folder.display()
            )
        );
        assert!(doc.modified);
        assert_eq!(fs::read_to_string(&path).unwrap(), "old\n");
    }

    #[test]
    fn saving_through_a_link_to_a_missing_file_creates_that_file() {
        let dir = TestDir::new("save-danglinglink");
        let link = dir.file("link.txt");
        std::os::unix::fs::symlink("real.txt", &link).unwrap();
        let mut doc = Document::open(&link).unwrap();
        assert!(doc.is_new);
        doc.replace(0..0, "via link\n");
        doc.save().unwrap();
        assert!(
            fs::symlink_metadata(&link)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert_eq!(
            fs::read_to_string(dir.file("real.txt")).unwrap(),
            "via link\n"
        );
        assert_eq!(names(&dir), ["link.txt", "real.txt"]);
    }

    #[test]
    fn a_private_file_stays_private() {
        use std::os::unix::fs::PermissionsExt;
        let dir = TestDir::new("save-private");
        let path = dir.file("secret.txt");
        fs::write(&path, "secret\n").unwrap();
        set_mode(&path, 0o600);
        let seen_while_writing = std::cell::Cell::new(0);
        replace_file(&path, |mut file| {
            seen_while_writing.set(file.metadata()?.permissions().mode() & 0o777);
            file.write_all(b"still secret\n")?;
            Ok(13)
        })
        .unwrap();
        assert_eq!(seen_while_writing.get(), 0o600);
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        assert_eq!(fs::read_to_string(&path).unwrap(), "still secret\n");
    }

    #[test]
    fn what_is_not_a_text_file_is_refused_with_the_reason() {
        let dir = TestDir::new("open-refused");
        let why = |path: &Path| Document::open(path).err().expect("refused");

        assert_eq!(why(&dir.0), "it is a folder, not a file");

        let binary = dir.file("picture.png");
        fs::write(&binary, b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR").unwrap();
        assert_eq!(why(&binary), "it is a binary file, not text");

        let utf16 = dir.file("utf16.txt");
        fs::write(&utf16, b"\xFF\xFEh\0i\0").unwrap();
        assert_eq!(
            why(&utf16),
            "it is UTF-16 text, which minicode cannot read yet"
        );

        assert_eq!(why(Path::new("/dev/null")), "it is not a regular file");

        let unreadable = dir.file("unreadable.txt");
        fs::write(&unreadable, "text").unwrap();
        set_mode(&unreadable, 0o000);
        assert_eq!(why(&unreadable), "you have no permission to read it");

        // A path that goes "through" a file.
        let plain = dir.file("plain.txt");
        fs::write(&plain, "text").unwrap();
        assert_eq!(why(&plain.join("inside.txt")), "Not a directory");

        // Odd but harmless text still opens.
        fs::write(&plain, b"tabs\tand \x1b[1mescapes\x1b[0m and caf\xE9\n").unwrap();
        assert!(Document::open(&plain).is_ok());
        let empty = dir.file("empty.txt");
        fs::write(&empty, "").unwrap();
        let doc = Document::open(&empty).unwrap();
        assert!(!doc.is_new && doc.text.is_empty());
    }

    #[test]
    fn a_missing_file_opens_empty_and_is_created_on_save() {
        let dir = TestDir::new("save-new");
        let path = dir.file("fresh.txt");
        let mut doc = Document::open(&path).unwrap();
        assert!(doc.is_new && doc.text.is_empty() && !doc.modified);
        assert!(!path.exists());
        doc.replace(0..0, "hello\n");
        doc.save().unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "hello\n");

        assert!(
            Document::open(&dir.0).is_err(),
            "a folder is not a document"
        );

        // A file that was picked because it was there is not made anew.
        assert_eq!(
            Document::open_existing(&dir.file("vanished.txt")).err(),
            Some("it is no longer there".to_string())
        );
        assert!(!dir.file("vanished.txt").exists());
        let doc = Document::open_existing(&path).unwrap();
        assert!(!doc.is_new && doc.text.to_string() == "hello\n");
    }

    #[test]
    fn save_as_moves_the_document_to_another_file() {
        let dir = TestDir::new("save-as");
        let (first, second) = (dir.file("first.txt"), dir.file("second.txt"));
        fs::write(&first, "one\r\n").unwrap();
        let mut doc = Document::open(&first).unwrap();
        doc.replace(0..0, "more\n");
        assert_eq!(doc.save_as(&second).unwrap(), 11);
        assert_eq!(fs::read(&second).unwrap(), b"more\r\none\r\n");
        assert_eq!(
            fs::read(&first).unwrap(),
            b"one\r\n",
            "the old file is left"
        );
        assert!(!doc.modified && doc.name() == "second.txt");
        doc.replace(0..0, "x");
        doc.save().unwrap();
        assert_eq!(fs::read(&second).unwrap(), b"xmore\r\none\r\n");

        // Refused: the document stays with the file it had, still modified.
        doc.replace(0..0, "y");
        let why = doc.save_as(&dir.file("no-folder/third.txt")).unwrap_err();
        assert!(why.ends_with("no-folder does not exist"), "{why}");
        assert!(doc.modified && doc.path.as_deref() == Some(second.as_path()));
        assert_eq!(doc.save_as(&dir.0).unwrap_err(), "it is a folder");

        // A text that never had a file gets one, or stays without.
        let mut untitled = Document::empty();
        untitled.replace(0..0, "text");
        assert!(untitled.save_as(&dir.0).is_err());
        assert!(untitled.path.is_none() && untitled.is_new && untitled.modified);
        untitled.save_as(&dir.file("named.txt")).unwrap();
        assert!(!untitled.is_new && !untitled.modified);
        assert_eq!(fs::read_to_string(dir.file("named.txt")).unwrap(), "text");
    }

    #[test]
    fn the_same_file_is_recognised_however_it_is_written() {
        let dir = TestDir::new("same-file");
        let path = dir.file("here.txt");
        fs::write(&path, "x").unwrap();
        std::os::unix::fs::symlink("here.txt", dir.file("link.txt")).unwrap();
        let doc = Document::open(&path).unwrap();
        assert!(doc.is_at(&path));
        assert!(doc.is_at(&dir.0.join("../test-same-file/./here.txt")));
        assert!(doc.is_at(&dir.file("link.txt")));
        assert!(doc.is_at(Path::new("scratch/test-same-file/here.txt")));
        assert!(!doc.is_at(&dir.file("other.txt")));
        assert!(!doc.is_at(&dir.0));

        // Also for a file that does not exist yet.
        let new = Document::open(&dir.file("new.txt")).unwrap();
        assert!(new.is_at(&dir.0.join("../test-same-file/new.txt")));
        assert!(!new.is_at(&dir.file("newer.txt")));
        assert!(!Document::empty().is_at(&path), "no file, no match");
    }

    #[test]
    fn a_failed_save_leaves_the_document_modified() {
        let dir = TestDir::new("save-fail");
        let mut doc = Document::open(&dir.file("no-such-folder/file.txt")).unwrap();
        doc.replace(0..0, "text");
        assert!(doc.save().is_err());
        assert!(doc.modified);
    }
}
