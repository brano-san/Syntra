use super::*;
use crate::runtime::Cancellation;
use std::fs::{File, OpenOptions, hard_link, remove_file};
use std::io::{BufWriter, ErrorKind, Write};
use std::path::{Path, PathBuf};
use syntra_core::ids::NativeId;
use syntra_ui::effect::{ExportChat, ExportResult};

struct PartialFile(PathBuf);

impl Drop for PartialFile {
    fn drop(&mut self) {
        let _ = remove_file(&self.0);
    }
}

fn output(path: &Path) -> Result<(PartialFile, File)> {
    let partial = path.with_file_name(format!(".syntra-{}.partial", NativeId::unique().as_str()));
    let mut options = OpenOptions::new();
    options.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let file = options.open(&partial)?;
    Ok((PartialFile(partial), file))
}

impl Shelf {
    pub(crate) fn export_chat(&self, chat: ExportChat, path: &Path, cancel: &Cancellation) -> ExportResult {
        match self.write_chat(chat, path, || cancel.check()) {
            Ok(result) => result,
            Err(Error::Cancelled) => ExportResult::Cancelled,
            Err(_) => ExportResult::Failed,
        }
    }

    pub(crate) fn write_chat(&self, chat: ExportChat, path: &Path, mut check: impl FnMut() -> Result<()>) -> Result<ExportResult> {
        check()?;
        if !path.is_absolute() || !path.extension().is_some_and(|s| s.eq_ignore_ascii_case("md")) || !path.to_str().is_some_and(|s| crate::runtime::valid_path(&Target::Local, s)) {
            return Err(Error::InvalidData);
        }
        if path.try_exists()? {
            return Ok(ExportResult::Exists);
        }
        let stored = self.0.load(chat.session)?.wait()?;
        if stored.revision != chat.revision || stored.blocks != chat.blocks || stored.interrupted {
            return Ok(ExportResult::Incomplete);
        }
        let (partial, file) = output(path)?;
        let mut writer = BufWriter::with_capacity(64 << 10, file);
        let mut next = 0;
        let mut count = 0;
        let author = stored.meta.provider.label();
        let user = if chat.russian { "Вы" } else { "You" };
        let omitted = if chat.russian { "Вложения пропущены" } else { "Attachments omitted" };
        while next < chat.blocks {
            check()?;
            let end = chat.blocks.min(next.saturating_add(128));
            let page = self.0.export(chat.session, Scope::Foreground, next..end)?.wait()?;
            if page.through != chat.revision || page.blocks.is_empty() || !page.incomplete.is_empty() {
                return Ok(ExportResult::Incomplete);
            }
            for block in page.blocks {
                check()?;
                if block.id.0 != next || next >= end {
                    return Ok(ExportResult::Incomplete);
                }
                next += 1;
                let (name, text, files) = match &block.body {
                    Body::User { text, attachments, .. } => (user, text.as_ref(), !attachments.is_empty()),
                    Body::Assistant { text, complete: true, .. } => (author, text.as_str(), false),
                    Body::Assistant { complete: false, .. } => return Ok(ExportResult::Incomplete),
                    _ => continue,
                };
                if text.contains('\0') {
                    return Ok(ExportResult::Incomplete);
                }
                writeln!(writer, "## {name}\n")?;
                for bytes in text.as_bytes().chunks(64 << 10) {
                    check()?;
                    writer.write_all(bytes)?;
                }
                if files {
                    write!(writer, "\n\n*{omitted}*")?;
                }
                writer.write_all(b"\n\n")?;
                count += 1;
            }
        }
        if count == 0 {
            return Ok(ExportResult::Incomplete);
        }
        writer.flush()?;
        writer.get_ref().sync_all()?;
        drop(writer);
        check()?;
        let latest = self.0.load(chat.session)?.wait()?;
        if latest.revision != chat.revision || latest.blocks != chat.blocks || latest.interrupted {
            return Ok(ExportResult::Incomplete);
        }
        check()?;
        match hard_link(&partial.0, path) {
            Ok(()) => Ok(ExportResult::Saved(count)),
            Err(e) if e.kind() == ErrorKind::AlreadyExists => Ok(ExportResult::Exists),
            Err(e) => Err(e.into()),
        }
    }
}
