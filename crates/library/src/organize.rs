//! Organising the collection: playlist folders, smart playlists and the
//! folder view of the music folders on disk (with crates mirrored from
//! those folders).

use std::collections::BTreeMap;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};

use crate::store::WriteOp;
use crate::{
    search, Library, ListFolder, ListKind, Result, SmartList, SortColumn, Source, TrackId,
    TrackList,
};

/// Setting with the music folders shown in the folder view.
pub(crate) const FOLDER_VIEW: &str = "folder_view_roots";

/// A folder of the folder view.
#[derive(Debug, Clone, PartialEq)]
pub struct FolderNode {
    /// The folder.
    pub path: PathBuf,
    /// Its name.
    pub name: String,
    /// Key for [`Source::Folder`].
    pub key: u64,
    /// Tracks in it and below.
    pub count: usize,
    /// Sub folders (sorted by name).
    pub children: Vec<FolderNode>,
}

/// Key of a folder for [`Source::Folder`].
pub fn folder_key(p: &Path) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    p.hash(&mut h);
    h.finish()
}

/// Build the folder tree of `roots` from track paths.
pub fn build_tree(roots: &[PathBuf], paths: &[&Path]) -> Vec<FolderNode> {
    let mut out = Vec::new();
    for root in roots {
        // Track count per folder (the folder itself and every parent up to
        // the root count the track).
        let mut counts: BTreeMap<PathBuf, usize> = BTreeMap::new();
        counts.insert(root.clone(), 0);
        for p in paths {
            let Ok(rel) = p.strip_prefix(root) else {
                continue;
            };
            let mut dir = root.clone();
            *counts.entry(dir.clone()).or_default() += 1;
            let parts: Vec<_> = rel.components().collect();
            for c in parts.iter().take(parts.len().saturating_sub(1)) {
                dir.push(c);
                *counts.entry(dir.clone()).or_default() += 1;
            }
        }
        fn node(path: &Path, counts: &BTreeMap<PathBuf, usize>) -> FolderNode {
            let children = counts
                .range(path.to_path_buf()..)
                .skip(1)
                .take_while(|(p, _)| p.starts_with(path))
                .filter(|(p, _)| p.parent() == Some(path))
                .map(|(p, _)| node(p, counts))
                .collect();
            FolderNode {
                path: path.to_path_buf(),
                name: path
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_else(|| path.to_string_lossy().to_string()),
                key: folder_key(path),
                count: counts.get(path).copied().unwrap_or(0),
                children,
            }
        }
        out.push(node(root, &counts));
    }
    out
}

impl Library {
    // ----- playlist folders -------------------------------------------------

    /// All playlist folders.
    pub fn list_folders(&self) -> &[ListFolder] {
        &self.list_folders
    }

    /// Create a playlist folder.
    pub fn create_list_folder(&mut self, name: &str, parent: Option<u64>) -> Result<u64> {
        let id = self.next_id;
        self.next_id += 1;
        let f = ListFolder {
            id,
            name: name.to_string(),
            parent,
            sort: id as i64,
        };
        self.write(WriteOp::PutListFolder(f.clone()));
        self.list_folders.push(f);
        self.revision += 1;
        Ok(id)
    }

    /// Rename a playlist folder.
    pub fn rename_list_folder(&mut self, id: u64, name: &str) -> Result<()> {
        if let Some(f) = self.list_folders.iter_mut().find(|f| f.id == id) {
            f.name = name.to_string();
            let f = f.clone();
            self.write(WriteOp::PutListFolder(f));
        }
        Ok(())
    }

    /// Delete a playlist folder; what is in it moves to its parent.
    pub fn delete_list_folder(&mut self, id: u64) -> Result<()> {
        let Some(parent) = self
            .list_folders
            .iter()
            .find(|f| f.id == id)
            .map(|f| f.parent)
        else {
            return Ok(());
        };
        let subs: Vec<u64> = self
            .list_folders
            .iter()
            .filter(|f| f.parent == Some(id))
            .map(|f| f.id)
            .collect();
        for s in subs {
            self.move_folder(s, parent)?;
        }
        let lists: Vec<u64> = self
            .lists
            .iter()
            .filter(|l| l.folder == Some(id))
            .map(|l| l.id)
            .collect();
        let smart: Vec<u64> = self
            .smart
            .iter()
            .filter(|l| l.folder == Some(id))
            .map(|l| l.id)
            .collect();
        for l in lists.into_iter().chain(smart) {
            self.move_to_folder(l, parent)?;
        }
        self.list_folders.retain(|f| f.id != id);
        self.write(WriteOp::DeleteListFolder(id));
        self.revision += 1;
        Ok(())
    }

    /// Is `a` the folder `b` or inside it?
    fn folder_within(&self, mut a: Option<u64>, b: u64) -> bool {
        while let Some(x) = a {
            if x == b {
                return true;
            }
            a = self
                .list_folders
                .iter()
                .find(|f| f.id == x)
                .and_then(|f| f.parent);
        }
        false
    }

    /// Move a folder into another one (or to the top level). Moving a
    /// folder into itself or its own sub folder is ignored.
    pub fn move_folder(&mut self, id: u64, parent: Option<u64>) -> Result<()> {
        if self.folder_within(parent, id) {
            return Ok(());
        }
        if let Some(f) = self.list_folders.iter_mut().find(|f| f.id == id) {
            f.parent = parent;
            let f = f.clone();
            self.write(WriteOp::PutListFolder(f));
            self.revision += 1;
        }
        Ok(())
    }

    /// Move a playlist, crate or smart playlist into a folder.
    pub fn move_to_folder(&mut self, id: u64, folder: Option<u64>) -> Result<()> {
        if let Some(l) = self.lists.iter_mut().find(|l| l.id == id) {
            l.folder = folder;
            let l = l.clone();
            self.write(WriteOp::PutList(l));
        } else if let Some(m) = self.smart.iter_mut().find(|m| m.id == id) {
            m.folder = folder;
            let m = m.clone();
            self.write(WriteOp::PutSmart(m));
        }
        self.revision += 1;
        Ok(())
    }

    /// Put folder `id` before `before` among its siblings (drag to sort).
    pub fn reorder_folder(&mut self, id: u64, before: u64) -> Result<()> {
        let Some(target) = self.list_folders.iter().find(|f| f.id == before).cloned() else {
            return Ok(());
        };
        let mut sibs: Vec<ListFolder> = self
            .list_folders
            .iter()
            .filter(|f| f.parent == target.parent && f.id != id)
            .cloned()
            .collect();
        sibs.sort_by_key(|f| f.sort);
        let pos = sibs.iter().position(|f| f.id == before).unwrap_or(0);
        if let Some(mut me) = self.list_folders.iter().find(|f| f.id == id).cloned() {
            me.parent = target.parent;
            sibs.insert(pos, me);
        }
        for (k, f) in sibs.iter().enumerate() {
            if let Some(x) = self.list_folders.iter_mut().find(|x| x.id == f.id) {
                x.parent = f.parent;
                x.sort = k as i64;
                let x = x.clone();
                self.write(WriteOp::PutListFolder(x));
            }
        }
        self.revision += 1;
        Ok(())
    }

    // ----- smart playlists --------------------------------------------------

    /// All smart playlists.
    pub fn smart_lists(&self) -> &[SmartList] {
        &self.smart
    }

    /// A smart playlist.
    pub fn smart(&self, id: u64) -> Option<&SmartList> {
        self.smart.iter().find(|m| m.id == id)
    }

    /// Create a smart playlist (its id is set here).
    pub fn create_smart(&mut self, mut m: SmartList) -> Result<u64> {
        m.id = self.next_id;
        self.next_id += 1;
        self.write(WriteOp::PutSmart(m.clone()));
        let id = m.id;
        self.smart.push(m);
        self.revision += 1;
        Ok(id)
    }

    /// Change a smart playlist.
    pub fn update_smart(&mut self, m: SmartList) -> Result<()> {
        if let Some(x) = self.smart.iter_mut().find(|x| x.id == m.id) {
            *x = m.clone();
            self.write(WriteOp::PutSmart(m));
            self.revision += 1;
        }
        Ok(())
    }

    /// Delete a smart playlist.
    pub fn delete_smart(&mut self, id: u64) -> Result<()> {
        self.smart.retain(|m| m.id != id);
        self.write(WriteOp::DeleteSmart(id));
        self.revision += 1;
        Ok(())
    }

    /// The tracks of a smart playlist right now.
    pub fn smart_ids(&self, id: u64, ctx: &search::MatchCtx) -> Vec<TrackId> {
        let Some(m) = self.smart(id) else {
            return Vec::new();
        };
        let q = search::parse(&m.rules);
        let mut ids: Vec<TrackId> = self
            .tracks
            .iter()
            .filter(|t| {
                if m.match_any {
                    q.matches_any(t, ctx)
                } else {
                    q.matches(t, ctx)
                }
            })
            .map(|t| t.id)
            .collect();
        if let Some(col) = m.sort.filter(|c| *c != SortColumn::Index) {
            ids = self.sorted(ids, col, m.ascending);
        }
        if m.limit > 0 {
            ids.truncate(m.limit);
        }
        ids
    }

    // ----- folder view ------------------------------------------------------

    /// Music folders shown in the folder view (default: every imported
    /// folder).
    pub fn folder_view_roots(&self) -> Vec<PathBuf> {
        self.setting::<Vec<PathBuf>>(FOLDER_VIEW)
            .unwrap_or_else(|| self.folders.clone())
    }

    /// Show a music folder in the folder view (or not).
    pub fn set_folder_view(&mut self, root: &Path, on: bool) -> Result<()> {
        let mut roots = self.folder_view_roots();
        roots.retain(|r| r != root);
        if on {
            roots.push(root.to_path_buf());
        }
        self.revision += 1;
        self.set_setting(FOLDER_VIEW, &roots)
    }

    /// The folder tree of the music folders (cached per revision).
    pub fn folder_tree(&self) -> Vec<FolderNode> {
        if let Ok(c) = self.tree_cache.lock() {
            if let Some((rev, t)) = c.as_ref() {
                if *rev == self.revision {
                    return t.clone();
                }
            }
        }
        let paths: Vec<&Path> = self.tracks.iter().map(|t| t.path.as_path()).collect();
        let tree = build_tree(&self.folder_view_roots(), &paths);
        if let Ok(mut keys) = self.folder_keys.lock() {
            fn walk(n: &FolderNode, k: &mut std::collections::HashMap<u64, PathBuf>) {
                k.insert(n.key, n.path.clone());
                for c in &n.children {
                    walk(c, k);
                }
            }
            for n in &tree {
                walk(n, &mut keys);
            }
        }
        if let Ok(mut c) = self.tree_cache.lock() {
            *c = Some((self.revision, tree.clone()));
        }
        tree
    }

    /// Path of a folder key (see [`Library::folder_tree`]).
    pub fn folder_path(&self, key: u64) -> Option<PathBuf> {
        let known = self.folder_keys.lock().ok()?.get(&key).cloned();
        known.or_else(|| {
            self.folder_tree();
            self.folder_keys.lock().ok()?.get(&key).cloned()
        })
    }

    /// Tracks in a folder (`recursive`: with its sub folders).
    pub fn folder_ids(&self, dir: &Path, recursive: bool) -> Vec<TrackId> {
        self.tracks
            .iter()
            .filter(|t| {
                if recursive {
                    t.path.starts_with(dir)
                } else {
                    t.path.parent() == Some(dir)
                }
            })
            .map(|t| t.id)
            .collect()
    }

    // ----- crates mirrored from folders -------------------------------------

    /// Mirror the folders below `root` as crates: a playlist folder named
    /// like `root` with one crate per folder that holds tracks, connected
    /// to that folder. Returns the crates made (existing ones are kept).
    pub fn mirror_as_crates(&mut self, root: &Path) -> Result<usize> {
        let name = root
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| root.to_string_lossy().to_string());
        let folder = match self
            .list_folders
            .iter()
            .find(|f| f.parent.is_none() && f.name == name)
        {
            Some(f) => f.id,
            None => self.create_list_folder(&name, None)?,
        };
        let mut dirs: BTreeMap<PathBuf, Vec<TrackId>> = BTreeMap::new();
        for t in &self.tracks {
            if let (Ok(_), Some(d)) = (t.path.strip_prefix(root), t.path.parent()) {
                dirs.entry(d.to_path_buf()).or_default().push(t.id);
            }
        }
        let mut made = 0;
        for (dir, ids) in dirs {
            if self.lists.iter().any(|l| l.linked.as_deref() == Some(&dir)) {
                continue;
            }
            let rel = dir
                .strip_prefix(root)
                .ok()
                .filter(|r| !r.as_os_str().is_empty())
                .map(|r| {
                    r.components()
                        .map(|c| c.as_os_str().to_string_lossy())
                        .collect::<Vec<_>>()
                        .join(" / ")
                })
                .unwrap_or_else(|| name.clone());
            let id = self.next_id;
            self.next_id += 1;
            let l = TrackList {
                id,
                name: rel,
                kind: ListKind::Crate,
                tracks: ids,
                folder: Some(folder),
                linked: Some(dir),
            };
            self.write(WriteOp::PutList(l.clone()));
            self.lists.push(l);
            made += 1;
        }
        self.revision += 1;
        Ok(made)
    }

    /// New tracks go into the connected crate of their folder (never
    /// removed automatically; a crate for a new folder is created if the
    /// root is mirrored). Returns how many entries were added.
    pub fn update_linked_crates(&mut self, new: &[TrackId]) -> Result<usize> {
        let mut added = 0;
        let mut changed = Vec::new();
        for id in new {
            let Some(dir) = self
                .get(*id)
                .and_then(|t| t.path.parent().map(Path::to_path_buf))
            else {
                continue;
            };
            if let Some(l) = self
                .lists
                .iter_mut()
                .find(|l| l.linked.as_deref() == Some(&dir))
            {
                if !l.tracks.contains(id) {
                    l.tracks.push(*id);
                    added += 1;
                    if !changed.contains(&l.id) {
                        changed.push(l.id);
                    }
                }
            }
        }
        for id in changed {
            if let Some(l) = self.list(id).cloned() {
                self.write(WriteOp::PutList(l));
            }
        }
        // New folders below a mirrored root get their own crate.
        let roots: Vec<PathBuf> = self
            .lists
            .iter()
            .filter_map(|l| l.linked.clone())
            .filter_map(|d| self.folders.iter().find(|r| d.starts_with(r)).cloned())
            .collect();
        let mut seen = std::collections::HashSet::new();
        for r in roots {
            if seen.insert(r.clone()) {
                added += self.mirror_as_crates(&r)?;
            }
        }
        if added > 0 {
            self.revision += 1;
        }
        Ok(added)
    }

    /// "Disconnect": a mirrored crate becomes a normal crate.
    pub fn unlink_crate(&mut self, id: u64) -> Result<()> {
        if let Some(l) = self.lists.iter_mut().find(|l| l.id == id) {
            l.linked = None;
            let l = l.clone();
            self.write(WriteOp::PutList(l));
            self.revision += 1;
        }
        Ok(())
    }

    /// Track ids of any source (smart playlists evaluated now).
    pub fn ids_of(&self, source: Source, ctx: &search::MatchCtx) -> Vec<TrackId> {
        match source {
            Source::Smart(id) => self.smart_ids(id, ctx),
            other => self.source_ids(other),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Track;

    fn lib_with(paths: &[&str]) -> Library {
        let mut lib = Library::in_memory();
        lib.folders = vec![PathBuf::from("/m")];
        lib.add_scanned(
            paths
                .iter()
                .map(|p| Track {
                    path: PathBuf::from(p),
                    title: p.to_string(),
                    genre: if p.contains("Techno") {
                        "Techno".into()
                    } else {
                        "House".into()
                    },
                    bpm: if p.contains("Techno") { 130.0 } else { 122.0 },
                    rating: if p.contains("Peak") { 5 } else { 2 },
                    ..Default::default()
                })
                .collect(),
        )
        .unwrap();
        lib
    }

    #[test]
    fn folder_tree_follows_the_disk_layout() {
        let lib = lib_with(&[
            "/m/Techno/2024/Peak Time/a.mp3",
            "/m/Techno/2024/Peak Time/b.mp3",
            "/m/Techno/2023/c.mp3",
            "/m/House/d.mp3",
            "/m/e.mp3",
            "/other/x.mp3",
        ]);
        let tree = lib.folder_tree();
        assert_eq!(tree.len(), 1);
        let root = &tree[0];
        assert_eq!((root.name.as_str(), root.count), ("m", 5));
        let names: Vec<&str> = root.children.iter().map(|c| c.name.as_str()).collect();
        assert_eq!(names, vec!["House", "Techno"]);
        let techno = &root.children[1];
        assert_eq!(techno.count, 3);
        assert_eq!(techno.children[1].children[0].name, "Peak Time");
        let peak = techno.children[1].children[0].key;
        let dir = lib.folder_path(peak).unwrap();
        assert_eq!(lib.folder_ids(&dir, false).len(), 2);
        assert_eq!(lib.folder_ids(Path::new("/m/Techno"), true).len(), 3);
        assert_eq!(lib.folder_ids(Path::new("/m/Techno"), false).len(), 0);
    }

    #[test]
    fn mirrored_crates_grow_and_keep_manual_changes() {
        let mut lib = lib_with(&["/m/Techno/a.mp3", "/m/Techno/b.mp3", "/m/House/c.mp3"]);
        assert_eq!(lib.mirror_as_crates(Path::new("/m")).unwrap(), 2);
        assert_eq!(lib.list_folders().len(), 1);
        let techno = lib.lists().iter().find(|l| l.name == "Techno").unwrap().id;
        assert!(lib.list(techno).unwrap().linked.is_some());
        // A manual change: one track removed, a house track added.
        let a = lib.find_by_path(Path::new("/m/Techno/a.mp3")).unwrap().id;
        let c = lib.find_by_path(Path::new("/m/House/c.mp3")).unwrap().id;
        lib.remove_from_list(techno, &[a]).unwrap();
        lib.add_to_list(techno, &[c]).unwrap();
        // New files: one in Techno, one in a new folder.
        let new = lib
            .add_scanned(vec![
                Track {
                    path: "/m/Techno/n.mp3".into(),
                    ..Default::default()
                },
                Track {
                    path: "/m/Disco/d.mp3".into(),
                    ..Default::default()
                },
            ])
            .unwrap();
        lib.update_linked_crates(&new).unwrap();
        let t = &lib.list(techno).unwrap().tracks;
        assert!(
            t.contains(&new[0]) && t.contains(&c),
            "new added, manual kept"
        );
        assert!(!t.contains(&a), "manual removal not undone");
        assert!(
            lib.lists().iter().any(|l| l.name == "Disco"),
            "crate for a new folder"
        );
        // Disconnect.
        lib.unlink_crate(techno).unwrap();
        assert!(lib.list(techno).unwrap().linked.is_none());
        // Mirroring again makes no duplicates for connected folders.
        let before = lib.lists().len();
        lib.mirror_as_crates(Path::new("/m")).unwrap();
        assert_eq!(
            lib.lists().len(),
            before + 1,
            "only the disconnected one again"
        );
    }

    #[test]
    fn playlist_folders_nest_and_deleting_keeps_the_content() {
        let mut lib = lib_with(&["/m/a.mp3"]);
        let top = lib.create_list_folder("Gigs", None).unwrap();
        let sub = lib.create_list_folder("2024", Some(top)).unwrap();
        let p = lib.create_list("Club", ListKind::Playlist).unwrap();
        lib.move_to_folder(p, Some(sub)).unwrap();
        // No folder inside itself.
        lib.move_folder(top, Some(sub)).unwrap();
        assert_eq!(
            lib.list_folders()
                .iter()
                .find(|f| f.id == top)
                .unwrap()
                .parent,
            None
        );
        lib.delete_list_folder(sub).unwrap();
        assert_eq!(lib.list(p).unwrap().folder, Some(top), "moved up");
        lib.delete_list_folder(top).unwrap();
        assert_eq!(lib.list(p).unwrap().folder, None);
        assert!(lib.list_folders().is_empty());
        // Sorting by dragging.
        let a = lib.create_list_folder("A", None).unwrap();
        let b = lib.create_list_folder("B", None).unwrap();
        lib.reorder_folder(b, a).unwrap();
        let mut f: Vec<_> = lib.list_folders().to_vec();
        f.sort_by_key(|x| x.sort);
        assert_eq!(f[0].id, b);
    }

    #[test]
    fn smart_playlists_follow_their_rules() {
        let mut lib = lib_with(&["/m/Techno/Peak/a.mp3", "/m/Techno/b.mp3", "/m/House/c.mp3"]);
        let ctx = search::MatchCtx::default();
        let id = lib
            .create_smart(SmartList {
                name: "Peak Techno".into(),
                rules: "genre:techno rating:>=3".into(),
                ascending: true,
                ..Default::default()
            })
            .unwrap();
        assert_eq!(lib.smart_ids(id, &ctx).len(), 1);
        let mut m = lib.smart(id).unwrap().clone();
        m.match_any = true;
        lib.update_smart(m).unwrap();
        assert_eq!(lib.smart_ids(id, &ctx).len(), 2, "any rule");
        // Updates by itself when tracks change.
        let c = lib.find_by_path(Path::new("/m/House/c.mp3")).unwrap().id;
        lib.update(c, |t| t.genre = "Techno".into()).unwrap();
        assert_eq!(lib.smart_ids(id, &ctx).len(), 3);
        let mut m = lib.smart(id).unwrap().clone();
        m.limit = 1;
        m.sort = Some(SortColumn::Rating);
        m.ascending = false;
        lib.update_smart(m).unwrap();
        let r = lib.smart_ids(id, &ctx);
        assert_eq!(r.len(), 1);
        assert_eq!(lib.get(r[0]).unwrap().rating, 5);
        assert_eq!(lib.ids_of(Source::Smart(id), &ctx), r);
    }
}

#[cfg(test)]
mod persist {
    use super::*;

    #[test]
    fn folders_smart_lists_breaks_and_links_survive_a_restart() {
        let dir = std::env::temp_dir().join(format!("cratedeck_org_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("library.sqlite");
        let (f, s, l);
        {
            let mut lib = Library::open(&path).unwrap();
            lib.folders = vec!["/m".into()];
            lib.add_scanned(vec![crate::Track {
                path: "/m/House/a.mp3".into(),
                genre: "House".into(),
                ..Default::default()
            }])
            .unwrap();
            f = lib.create_list_folder("Gigs", None).unwrap();
            s = lib
                .create_smart(SmartList {
                    name: "House".into(),
                    folder: Some(f),
                    rules: "genre:house".into(),
                    sort: Some(SortColumn::Bpm),
                    limit: 10,
                    ..Default::default()
                })
                .unwrap();
            lib.mirror_as_crates(Path::new("/m")).unwrap();
            l = lib.lists()[0].id;
            lib.start_new_session().unwrap();
        }
        let lib = Library::open(&path).unwrap();
        assert_eq!(lib.list_folders().len(), 2, "Gigs and the mirror folder");
        let m = lib.smart(s).unwrap();
        assert_eq!(
            (m.folder, m.sort, m.limit),
            (Some(f), Some(SortColumn::Bpm), 10)
        );
        assert_eq!(
            lib.list(l).unwrap().linked.as_deref(),
            Some(Path::new("/m/House"))
        );
        assert_eq!(lib.history_breaks.len(), 1);
        assert_eq!(lib.source_ids(Source::Smart(s)).len(), 1);
        drop(lib);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
