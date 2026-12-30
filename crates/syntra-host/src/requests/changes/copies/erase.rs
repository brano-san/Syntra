use super::*;
use super::evidence::{Contents, Mark};

impl Evidence<'_> {
    pub(super) fn erase(&self, contents: Contents) -> Result<(), HostError> {
        self.unlink(contents).map_err(|_| kept(Kept::Changed))
    }

    fn unlink(&self, contents: Contents) -> Result<(), HostError> {
        let name = format!(".syntra-{}", syntra_core::ids::NativeId::unique().as_str());
        for (path, mark) in &contents.files {
            let parent = path.parent().ok_or_else(|| kept(Kept::Changed))?;
            if identity(self.path)? != self.own {
                return Err(kept(Kept::Changed));
            }
            identity(parent)?;
            let hidden = parent.join(&name);
            self.patient(|| fs::rename(path, &hidden))?;
            let removed = match self.mark(&hidden) {
                Ok(found) if found == *mark => self.patient(|| if matches!(mark, Mark::Link(_)) { fs::remove_file(&hidden).or_else(|_| fs::remove_dir(&hidden)) } else { fs::remove_file(&hidden) }),
                Ok(_) => Err(kept(Kept::Changed)),
                Err(error) => Err(error),
            };
            if let Err(error) = removed {
                if fs::hard_link(&hidden, path).is_ok() {
                    let _ = fs::remove_file(&hidden);
                }
                return Err(error);
            }
        }
        for folder in contents.folders.iter().skip(1).rev() {
            identity(folder)?;
            self.patient(|| fs::remove_dir(folder))?;
        }
        for entry in fs::read_dir(self.path)? {
            if entry?.file_name() != ".git" {
                return Err(kept(Kept::Changed));
            }
        }
        self.staged()?;
        self.history()?;
        self.vet()?;
        let link = self.path.join(".git");
        let text = fs::read(&link)?;
        fs::remove_file(&link)?;
        if let Err(error) = self.patient(|| fs::remove_dir(self.path)) {
            if let Ok(mut file) = OpenOptions::new().write(true).create_new(true).open(&link) {
                let _ = file.write_all(&text);
            }
            return Err(error);
        }
        Ok(())
    }
}
