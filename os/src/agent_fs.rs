//! Protected Easy-FS files and their on-disk catalog.

use crate::agent_runtime_abi::*;
use crate::capability::{self, CapabilityRights as Rights, ResourceType};
use crate::fs::ROOT_INODE;
use crate::p11_stats as stats;
use crate::sync::UPIntrFreeCell;
use crate::task::ProcessControlBlock;
use crate::timer::get_time_ms;
use crate::tool_runtime::{Args, Outcome, SCOPED, SELF_ONLY, Tool, arg, put, tool};
use alloc::{sync::Arc, vec::Vec};
use easy_fs::Inode;

#[path = "agent_query.rs"]
pub(crate) mod live;

const CATALOG_NAME: &str = "af.@catalog";
const FORMAT: &[u8; 8] = b"AGFSv1\0\0";
const MAX_FILES: usize = 1024;
const MAX_TAGS: usize = 4;
const MAX_POSTINGS: usize = MAX_FILES * (MAX_TAGS + 2);
const MAX_FILE_BYTES: usize = 64 * 1024;
const IO_BYTES: usize = 2048;
const MAX_PAGE: usize = 8;
const CELL: usize = 512;
const RECOVERY_BYTES: usize = 32;
const EIO: isize = -5;
const EACCES: isize = -13;
const EINVAL: isize = -22;
const ENOSPC: isize = -28;

pub static TOOLS: &[Tool] = &[
    tool(
        FS_READ,
        "fs_read",
        &[
            arg("file", ARG_U64, 8),
            arg("offset", ARG_U64, 8),
            arg("count", ARG_U64, 8),
        ],
        RESULT_BYTES,
        IO_BYTES,
        SCOPED,
        read,
    ),
    tool(
        FS_READ_SNAPSHOT,
        "fs_read_snapshot",
        &[arg("file", ARG_U64, 8)],
        RESULT_RECORD,
        16 + WORKER_SNAPSHOT_BYTES,
        SCOPED,
        read_snapshot,
    ),
    tool(
        FS_WRITE,
        "fs_write",
        &[
            arg("file", ARG_U64, 8),
            arg("offset", ARG_U64, 8),
            arg("data", ARG_BYTES, IO_BYTES as u16),
        ],
        RESULT_RECORD,
        16,
        SCOPED,
        write,
    ),
    tool(
        FS_LIST,
        "fs_list",
        &[arg("after", ARG_U64, 8), arg("limit", ARG_U64, 8)],
        RESULT_PAGE,
        16 + MAX_PAGE * FILE_ROW_SIZE,
        SCOPED,
        list,
    ),
    tool(
        QUERY_FILE,
        "query_file",
        &[
            arg("after", ARG_U64, 8),
            arg("limit", ARG_U64, 8),
            arg("filters", ARG_BYTES, 256),
        ],
        RESULT_PAGE,
        16 + MAX_PAGE * FILE_ROW_SIZE,
        SCOPED,
        query,
    ),
    tool(
        FS_CREATE,
        "fs_create",
        &[arg("name", ARG_TEXT, 24)],
        RESULT_RECORD,
        8,
        SELF_ONLY,
        create,
    ),
    tool(
        FS_ATTR_GET,
        "fs_attr_get",
        &[arg("file", ARG_U64, 8), arg("key", ARG_U64, 8)],
        RESULT_BYTES,
        64,
        SCOPED,
        attr_get,
    ),
    tool(
        FS_ATTR_SET,
        "fs_attr_set",
        &[
            arg("file", ARG_U64, 8),
            arg("key", ARG_U64, 8),
            arg("value", ARG_BYTES, 64),
        ],
        RESULT_RECORD,
        0,
        SCOPED,
        attr_set,
    ),
    tool(
        FS_ATTR_DELETE,
        "fs_attr_delete",
        &[arg("file", ARG_U64, 8), arg("key", ARG_U64, 8)],
        RESULT_RECORD,
        0,
        SCOPED,
        attr_delete,
    ),
    tool(
        FS_REMOVE,
        "fs_remove",
        &[arg("file", ARG_U64, 8)],
        RESULT_RECORD,
        0,
        SELF_ONLY,
        remove,
    ),
    tool(
        FS_GRANT,
        "fs_grant",
        &[
            arg("file", ARG_U64, 8),
            arg("pid", ARG_U64, 8),
            arg("instance", ARG_U64, 8),
            arg("rights", ARG_U64, 8),
            arg("ttl_ms", ARG_U64, 8),
        ],
        RESULT_RECORD,
        8,
        SELF_ONLY,
        grant,
    ),
    tool(
        FS_TRUNCATE,
        "fs_truncate",
        &[arg("file", ARG_U64, 8)],
        RESULT_RECORD,
        8,
        SCOPED,
        truncate,
    ),
    tool(
        FS_RECOVERY_KEY,
        "fs_recovery_key",
        &[
            arg("file", ARG_U64, 8),
            arg("key", ARG_BYTES, RECOVERY_BYTES as u16),
        ],
        RESULT_RECORD,
        0,
        SELF_ONLY,
        configure_recovery,
    ),
    tool(
        FS_RECOVER,
        "fs_recover",
        &[
            arg("file", ARG_U64, 8),
            arg("key", ARG_BYTES, RECOVERY_BYTES as u16),
        ],
        RESULT_RECORD,
        0,
        SELF_ONLY,
        recover,
    ),
];

// A row has no Rust layout dependency. Disk records occupy one block and include a checksum.
#[derive(Clone, Copy)]
struct Row([u8; FILE_ROW_SIZE], [u8; RECOVERY_BYTES]);

impl Row {
    fn id(&self) -> u64 {
        le_u64(&self.0, 0).unwrap()
    }
    fn owner(&self) -> &[u8] {
        &self.0[8..24]
    }
    fn version(&self) -> u64 {
        le_u64(&self.0, 24).unwrap()
    }
    fn size(&self) -> usize {
        le_u32(&self.0, 48).unwrap() as usize
    }
    fn active(&self) -> bool {
        self.0[56] & 1 != 0
    }
    fn indexed(&self) -> bool {
        self.0[56] & 2 != 0
    }
    fn value(&self, key: u8) -> Option<&[u8]> {
        let b = &self.0;
        let v = match key {
            FS_OWNER => &b[8..24],
            FS_CREATED => &b[32..40],
            FS_MODIFIED => &b[40..48],
            FS_PRIORITY if b[56] & 4 != 0 => &b[64..72],
            FS_NAME => &b[72..72 + b[57] as usize],
            FS_TYPE => &b[96..96 + b[58] as usize],
            FS_TAGS => &b[120..120 + b[59] as usize],
            FS_KEYWORD if self.indexed() => &b[184..184 + b[60] as usize],
            _ => return None,
        };
        (!v.is_empty()).then_some(v)
    }

    fn valid(&self, id: usize) -> bool {
        self.id() == id as u64
            && self.0[56] <= 7
            && self.0[57] <= 24
            && self.0[58] <= 24
            && self.0[59] <= 64
            && self.0[60] <= 72
            && self.size() <= MAX_FILE_BYTES
            && (!self.active() || self.0[57] != 0)
    }
}

#[derive(Clone, Copy, Eq, Ord, PartialEq, PartialOrd)]
struct Key(u8, [u8; 24], u8);

impl Key {
    fn new(field: u8, value: &[u8]) -> Option<Self> {
        let mut key = Self(field, [0; 24], u8::try_from(value.len()).ok()?);
        key.1.get_mut(..value.len())?.copy_from_slice(value);
        Some(key)
    }
}

type Posting = (Key, usize);

struct Catalog {
    file: Arc<Inode>,
    boot: u64,
    rows: Vec<Row>,
    postings: Vec<Posting>,
    pending: Option<(usize, Option<Row>)>,
    revision: u64,
}

static STATE: UPIntrFreeCell<Option<Catalog>> = unsafe { UPIntrFreeCell::new(None) };

fn checksum(data: &[u8]) -> u64 {
    data.iter().fold(0xcbf29ce484222325, |n, b| {
        (n ^ u64::from(*b)).wrapping_mul(0x100000001b3)
    })
}

fn store(file: &Inode, slot: usize, bytes: &[u8]) -> Outcome {
    let mut block = [0; CELL];
    block[..bytes.len()].copy_from_slice(bytes);
    let hash = checksum(&block[..CELL - 8]);
    block[CELL - 8..].copy_from_slice(&hash.to_le_bytes());
    file.try_write_at(slot * CELL, &block)
        .filter(|&n| n == CELL)
        .ok_or(ENOSPC)?;
    Ok(())
}

fn load(file: &Inode, slot: usize, block: &mut [u8; CELL]) -> Outcome {
    if file.read_at(slot * CELL, block) != CELL
        || le_u64(block, CELL - 8) != Some(checksum(&block[..CELL - 8]))
    {
        return Err(EIO);
    }
    Ok(())
}

fn store_row(file: &Inode, row: &Row) -> Outcome {
    let mut bytes = [0; FILE_ROW_SIZE + RECOVERY_BYTES];
    bytes[..FILE_ROW_SIZE].copy_from_slice(&row.0);
    bytes[FILE_ROW_SIZE..].copy_from_slice(&row.1);
    store(file, row.id() as usize, &bytes)
}

fn physical_name(id: usize) -> [u8; 7] {
    let mut name = *b"af.0000";
    for i in 0..4 {
        name[6 - i] += ((id / 10usize.pow(i as u32)) % 10) as u8;
    }
    name
}

fn inode(row: &Row) -> Result<Arc<Inode>, isize> {
    let name = physical_name(row.id() as usize);
    let inode = ROOT_INODE
        .find(core::str::from_utf8(&name).map_err(|_| EIO)?)
        .ok_or(EIO)?;
    if le_u32(&row.0, 52) != Some(inode.id()) {
        return Err(EIO);
    }
    Ok(inode)
}

fn keys(row: &Row, mut visit: impl FnMut(Key)) {
    for field in [FS_OWNER, FS_TYPE, FS_TAGS] {
        if let Some(bytes) = row.value(field) {
            if field == FS_TAGS {
                for tag in bytes.split(|b| *b == b',').take(MAX_TAGS) {
                    if let Some(key) = Key::new(field, tag) {
                        visit(key);
                    }
                }
            } else if let Some(key) = Key::new(field, bytes) {
                visit(key);
            }
        }
    }
}

impl Catalog {
    fn mount() -> Result<Self, isize> {
        let (file, epoch) = if let Some(file) = ROOT_INODE.find(CATALOG_NAME) {
            let mut block = [0; CELL];
            // An empty catalog can be left by a crash during initial creation.
            if file.size() == 0 {
                (file, 0)
            } else {
                load(&file, 0, &mut block)?;
                if &block[..8] != FORMAT {
                    return Err(EIO);
                }
                (file, le_u64(&block, 8).ok_or(EIO)?)
            }
        } else {
            (ROOT_INODE.create(CATALOG_NAME).ok_or(ENOSPC)?, 0)
        };
        let size = file.size();
        if size % CELL != 0 || size > (MAX_FILES + 1) * CELL {
            return Err(EIO);
        }
        let boot = epoch.checked_add(1).ok_or(-75isize)?;
        let mut rows = Vec::new();
        let mut postings = Vec::new();
        rows.try_reserve_exact(MAX_FILES).map_err(|_| -12isize)?;
        postings
            .try_reserve_exact(MAX_POSTINGS)
            .map_err(|_| -12isize)?;
        let mut block = [0; CELL];
        for id in 1..size / CELL {
            load(&file, id, &mut block)?;
            let mut row = Row(
                block[..FILE_ROW_SIZE].try_into().map_err(|_| EIO)?,
                block[FILE_ROW_SIZE..FILE_ROW_SIZE + RECOVERY_BYTES]
                    .try_into()
                    .map_err(|_| EIO)?,
            );
            if !row.valid(id) {
                return Err(EIO);
            }
            if row.active() && !row.indexed() {
                summarize(inode(&row)?.as_ref(), &mut row);
                store_row(&file, &row)?;
            }
            if row.active() {
                keys(&row, |key| postings.push((key, id)));
            }
            rows.push(row);
        }
        postings.sort_unstable();
        postings.dedup();
        let mut header = [0; 16];
        header[..8].copy_from_slice(FORMAT);
        header[8..].copy_from_slice(&boot.to_le_bytes());
        store(&file, 0, &header)?;
        Ok(Self {
            file,
            boot,
            rows,
            postings,
            pending: None,
            revision: 0,
        })
    }

    fn row(&self, id: u64) -> Result<Row, isize> {
        let id = id.checked_sub(1).ok_or(-2isize)? as usize;
        self.rows.get(id).filter(|r| r.active()).copied().ok_or(-2)
    }

    fn save(&mut self, row: Row) -> Outcome {
        stats::inc(stats::CATALOG_WRITES);
        let id = row.id() as usize;
        if cfg!(feature = "live-query") && self.revision == u64::MAX {
            return Err(-75);
        }
        store_row(&self.file, &row)?;
        // Each current native tool modifies one row, possibly via multiple saves.
        if cfg!(feature = "live-query") && self.pending.is_none() {
            self.pending = Some((id, self.rows.get(id - 1).copied()));
        }
        let old = if id > self.rows.len() {
            self.rows.push(row);
            None
        } else {
            Some(core::mem::replace(&mut self.rows[id - 1], row))
        };
        if let Some(old) = old.filter(|r| r.active()) {
            keys(&old, |key| {
                if let Ok(i) = self.postings.binary_search(&(key, id)) {
                    self.postings.remove(i);
                }
            });
        }
        if row.active() {
            keys(&row, |key| {
                if let Err(i) = self.postings.binary_search(&(key, id)) {
                    self.postings.insert(i, (key, id));
                }
            });
        }
        Ok(())
    }

    fn posting(&self, key: Key) -> &[Posting] {
        let low = self.postings.partition_point(|item| item.0 < key);
        let high = self.postings.partition_point(|item| item.0 <= key);
        &self.postings[low..high]
    }
}

fn with_catalog<T>(f: impl FnOnce(&mut Catalog) -> Result<T, isize>) -> Result<T, isize> {
    // Native FS tools never schedule in their transaction; timer IRQs do not enter the catalog.
    let state = STATE.exclusive_access().take();
    let mut state = match state {
        Some(state) => state,
        None => Catalog::mount()?,
    };
    let result = f(&mut state);
    if let Some((id, old)) = state.pending.take() {
        let row = &state.rows[id - 1];
        if old.as_ref().map(|r| &r.0) != Some(&row.0) {
            state.revision += 1;
            stats::inc(stats::CATALOG_REVISIONS);
            live::change(old.as_ref(), row, state.revision);
        }
    }
    *STATE.exclusive_access() = Some(state);
    result
}

fn owner(caller: &Arc<ProcessControlBlock>, boot: u64) -> Result<[u8; 16], isize> {
    let binding = caller
        .inner_exclusive_access()
        .agent_domain
        .clone()
        .ok_or(EACCES)?;
    if binding.domain.snapshot().generation != binding.generation {
        return Err(-116);
    }
    let mut scope = [0; 16];
    scope[..8].copy_from_slice(&boot.to_le_bytes());
    scope[8..].copy_from_slice(&binding.domain.id().to_le_bytes());
    Ok(scope)
}

enum Scope {
    Owner([u8; 16]),
    Grant(u64),
}
impl Scope {
    fn permits(&self, row: &Row) -> bool {
        match self {
            Self::Owner(owner) => row.owner() == owner,
            Self::Grant(id) => *id == row.id(),
        }
    }
}

fn scope(
    caller: &Arc<ProcessControlBlock>,
    cat: &Catalog,
    cap: u64,
    right: Rights,
) -> Result<Scope, isize> {
    if cap == 0 {
        Ok(Scope::Owner(owner(caller, cat.boot)?))
    } else {
        capability::resource_scope(caller, cap, ResourceType::File, right).map(Scope::Grant)
    }
}

fn authorized<T>(
    caller: &Arc<ProcessControlBlock>,
    cap: u64,
    args: &Args<'_>,
    right: Rights,
    f: impl FnOnce(&mut Catalog, Row) -> Result<T, isize>,
) -> Result<T, isize> {
    with_catalog(|cat| {
        let access = scope(caller, cat, cap, right)?;
        let row = cat.row(args.number(0)).map_err(|_| EACCES)?;
        if !access.permits(&row) {
            return Err(EACCES);
        }
        f(cat, row)
    })
}

fn token(bytes: &[u8]) -> bool {
    !bytes.is_empty()
        && bytes
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(b))
}

fn create(
    caller: &Arc<ProcessControlBlock>,
    _: u64,
    args: &Args<'_>,
    out: &mut Vec<u8>,
) -> Outcome {
    let name = args.text(0).as_bytes();
    if !token(name) {
        return Err(EINVAL);
    }
    with_catalog(|cat| {
        let owner = owner(caller, cat.boot)?;
        if cat
            .rows
            .iter()
            .any(|r| r.active() && r.owner() == owner && r.value(FS_NAME) == Some(name))
        {
            return Err(-17);
        }
        let id = cat.rows.len() + 1;
        if id > MAX_FILES {
            return Err(ENOSPC);
        }
        let mut row = Row([0; FILE_ROW_SIZE], [0; RECOVERY_BYTES]);
        row.0[..8].copy_from_slice(&(id as u64).to_le_bytes());
        cat.save(row)?;
        let physical = physical_name(id);
        let file = ROOT_INODE
            .create(core::str::from_utf8(&physical).map_err(|_| EIO)?)
            .ok_or(ENOSPC)?;
        row.0[8..24].copy_from_slice(&owner);
        row.0[24..32].copy_from_slice(&1u64.to_le_bytes());
        let now = (get_time_ms() as u64).to_le_bytes();
        row.0[32..40].copy_from_slice(&now);
        row.0[40..48].copy_from_slice(&now);
        row.0[52..56].copy_from_slice(&file.id().to_le_bytes());
        row.0[56] = 3;
        row.0[57] = name.len() as u8;
        row.0[72..72 + name.len()].copy_from_slice(name);
        cat.save(row)?;
        crate::agent_loop::file_changed(le_u64(&owner, 8).unwrap(), id as u64, 1);
        put(out, id as u64);
        Ok(())
    })
}

fn read(
    caller: &Arc<ProcessControlBlock>,
    cap: u64,
    args: &Args<'_>,
    out: &mut Vec<u8>,
) -> Outcome {
    let offset = args.number(1) as usize;
    let count = args.number(2) as usize;
    if offset > MAX_FILE_BYTES || count > IO_BYTES {
        return Err(EINVAL);
    }
    authorized(caller, cap, args, Rights::FILE_READ, |_, row| {
        let file = inode(&row)?;
        let start = out.len();
        out.resize(start + count, 0);
        let n = file.read_at(offset, &mut out[start..]);
        out.truncate(start + n);
        Ok(())
    })
}

fn read_snapshot(
    caller: &Arc<ProcessControlBlock>,
    cap: u64,
    args: &Args<'_>,
    out: &mut Vec<u8>,
) -> Outcome {
    if cap == 0 {
        return Err(EACCES);
    }
    authorized(caller, cap, args, Rights::FILE_READ, |_, row| {
        let file = inode(&row)?;
        let start = out.len();
        put(out, row.version());
        put(out, file.size() as u64);
        out.resize(start + 16 + WORKER_SNAPSHOT_BYTES, 0);
        let len = file.read_at(0, &mut out[start + 16..]);
        out.truncate(start + 16 + len);
        Ok(())
    })
}

pub(crate) fn verify_snapshot_reader(caller: &Arc<ProcessControlBlock>, file_id: u64) -> Outcome {
    with_catalog(|cat| {
        let access = scope(caller, cat, 0, Rights::FILE_READ)?;
        let row = cat.row(file_id).map_err(|_| EACCES)?;
        if access.permits(&row) {
            Ok(())
        } else {
            Err(EACCES)
        }
    })
}

fn touch(row: &mut Row) {
    row.0[40..48].copy_from_slice(&(get_time_ms() as u64).to_le_bytes());
}

fn summarize(file: &Inode, row: &mut Row) {
    row.0[184..256].fill(0);
    let n = file.read_at(0, &mut row.0[184..256]);
    row.0[60] = n as u8;
    row.0[48..52].copy_from_slice(&(file.size() as u32).to_le_bytes());
    row.0[56] |= 2;
}

fn change_content(
    cat: &mut Catalog,
    mut row: Row,
    change: impl FnOnce(&Inode) -> Outcome,
) -> Result<(u64, usize), isize> {
    let file = inode(&row)?;
    let version = row.version().checked_add(1).ok_or(-75isize)?;
    row.0[24..32].copy_from_slice(&version.to_le_bytes());
    row.0[56] &= !2;
    row.0[60] = 0;
    row.0[184..256].fill(0);
    touch(&mut row);
    // Invalidate the index on disk before modifying data, including on power loss.
    cat.save(row)?;
    let result = change(&file);
    summarize(&file, &mut row);
    cat.save(row)?;
    crate::agent_loop::file_changed(le_u64(row.owner(), 8).unwrap(), row.id(), version);
    result?;
    Ok((version, row.size()))
}

fn write(
    caller: &Arc<ProcessControlBlock>,
    cap: u64,
    args: &Args<'_>,
    out: &mut Vec<u8>,
) -> Outcome {
    let offset = args.number(1) as usize;
    let bytes = args.bytes(2);
    if bytes.is_empty()
        || offset
            .checked_add(bytes.len())
            .is_none_or(|end| end > MAX_FILE_BYTES)
    {
        return Err(EINVAL);
    }
    authorized(caller, cap, args, Rights::FILE_WRITE, |cat, row| {
        let (version, _) = change_content(cat, row, |file| {
            file.try_write_at(offset, bytes)
                .filter(|n| *n == bytes.len())
                .ok_or(ENOSPC)?;
            Ok(())
        })?;
        put(out, bytes.len() as u64);
        put(out, version);
        Ok(())
    })
}

fn truncate(
    caller: &Arc<ProcessControlBlock>,
    cap: u64,
    args: &Args<'_>,
    out: &mut Vec<u8>,
) -> Outcome {
    authorized(caller, cap, args, Rights::FILE_WRITE, |cat, row| {
        let (version, _) = change_content(cat, row, |file| {
            file.clear();
            Ok(())
        })?;
        put(out, version);
        Ok(())
    })
}

fn attr_get(
    caller: &Arc<ProcessControlBlock>,
    cap: u64,
    args: &Args<'_>,
    out: &mut Vec<u8>,
) -> Outcome {
    let key = u8::try_from(args.number(1)).map_err(|_| EINVAL)?;
    if !(FS_TYPE..=FS_MODIFIED).contains(&key) {
        return Err(EINVAL);
    }
    authorized(caller, cap, args, Rights::FILE_QUERY, |_, row| {
        out.extend_from_slice(row.value(key).ok_or(-2isize)?);
        Ok(())
    })
}

fn update_attr(
    caller: &Arc<ProcessControlBlock>,
    cap: u64,
    args: &Args<'_>,
    value: Option<&[u8]>,
) -> Outcome {
    authorized(caller, cap, args, Rights::FILE_ATTR, |cat, mut row| {
        match args.number(1) {
            n if n == u64::from(FS_TYPE) => {
                let bytes = value.unwrap_or(&[]);
                if value.is_some() && (bytes.len() > 24 || !token(bytes)) {
                    return Err(EINVAL);
                }
                row.0[58] = bytes.len() as u8;
                row.0[96..120].fill(0);
                row.0[96..96 + bytes.len()].copy_from_slice(bytes);
            }
            n if n == u64::from(FS_TAGS) => {
                let bytes = value.unwrap_or(&[]);
                let tags = bytes.split(|b| *b == b',');
                if value.is_some()
                    && (bytes.len() > 64
                        || tags.clone().count() > MAX_TAGS
                        || tags.clone().any(|tag| tag.len() > 24 || !token(tag)))
                {
                    return Err(EINVAL);
                }
                row.0[59] = bytes.len() as u8;
                row.0[120..184].fill(0);
                row.0[120..120 + bytes.len()].copy_from_slice(bytes);
            }
            n if n == u64::from(FS_PRIORITY) => {
                if let Some(bytes) = value {
                    if bytes.len() != 8 {
                        return Err(EINVAL);
                    }
                    row.0[64..72].copy_from_slice(bytes);
                    row.0[56] |= 4;
                } else {
                    row.0[56] &= !4;
                    row.0[64..72].fill(0);
                }
            }
            _ => return Err(EACCES),
        }
        touch(&mut row);
        cat.save(row)?;
        crate::agent_loop::file_changed(le_u64(row.owner(), 8).unwrap(), row.id(), row.version());
        Ok(())
    })
}
fn attr_set(
    caller: &Arc<ProcessControlBlock>,
    cap: u64,
    args: &Args<'_>,
    _: &mut Vec<u8>,
) -> Outcome {
    update_attr(caller, cap, args, Some(args.bytes(2)))
}
fn attr_delete(
    caller: &Arc<ProcessControlBlock>,
    cap: u64,
    args: &Args<'_>,
    _: &mut Vec<u8>,
) -> Outcome {
    update_attr(caller, cap, args, None)
}

fn remove(
    caller: &Arc<ProcessControlBlock>,
    cap: u64,
    args: &Args<'_>,
    _: &mut Vec<u8>,
) -> Outcome {
    authorized(caller, cap, args, Rights::FILE_WRITE, |cat, mut row| {
        let file = inode(&row)?;
        let id = row.id();
        let domain = le_u64(row.owner(), 8).unwrap();
        row.0[8..].fill(0);
        row.1.fill(0);
        cat.save(row)?;
        capability::remove_resource(ResourceType::File, id);
        file.clear();
        crate::agent_loop::file_changed(domain, id, 0);
        Ok(())
    })
}

fn grant(
    caller: &Arc<ProcessControlBlock>,
    cap: u64,
    args: &Args<'_>,
    out: &mut Vec<u8>,
) -> Outcome {
    authorized(caller, cap, args, Rights::FILE_QUERY, |_, row| {
        let rights = Rights::from_bits(args.number(3)).ok_or(EINVAL)?;
        let id = capability::grant_resource(
            caller,
            args.number(1) as usize,
            args.number(2),
            ResourceType::File,
            row.id(),
            rights,
            args.number(4),
        )?;
        put(out, id as u64);
        Ok(())
    })
}

fn configure_recovery(
    caller: &Arc<ProcessControlBlock>,
    cap: u64,
    args: &Args<'_>,
    _: &mut Vec<u8>,
) -> Outcome {
    let key: [u8; RECOVERY_BYTES] = args.bytes(1).try_into().map_err(|_| EINVAL)?;
    // All zero disables recovery. The owner supplies a random, high-entropy key.
    authorized(caller, cap, args, Rights::FILE_WRITE, |cat, mut row| {
        row.1 = key;
        cat.save(row)
    })
}

fn recover(caller: &Arc<ProcessControlBlock>, _: u64, args: &Args<'_>, _: &mut Vec<u8>) -> Outcome {
    let key: [u8; RECOVERY_BYTES] = args.bytes(1).try_into().map_err(|_| EINVAL)?;
    with_catalog(|cat| {
        let mut row = cat.row(args.number(0)).map_err(|_| EACCES)?;
        let difference = row.1.iter().zip(key).fold(0, |d, (a, b)| d | (*a ^ b));
        if le_u64(row.owner(), 0) == Some(cat.boot)
            || row.1 == [0; RECOVERY_BYTES]
            || difference != 0
        {
            return Err(EACCES);
        }
        let new_owner = owner(caller, cat.boot)?;
        if cat.rows.iter().any(|other| {
            other.active()
                && other.owner() == new_owner
                && other.value(FS_NAME) == row.value(FS_NAME)
        }) {
            return Err(-17);
        }
        row.0[8..24].copy_from_slice(&new_owner);
        row.1.fill(0);
        touch(&mut row);
        cat.save(row)?;
        crate::agent_loop::file_changed(le_u64(&new_owner, 8).unwrap(), row.id(), row.version());
        Ok(())
    })
}

#[derive(Clone, Copy)]
struct Filter<'a> {
    field: u8,
    value: Option<&'a [u8]>,
}
impl Filter<'_> {
    fn matches(self, row: &Row) -> bool {
        let Some(value) = row.value(self.field) else {
            return false;
        };
        let Some(want) = self.value else {
            return true;
        };
        match self.field {
            FS_TAGS => value.split(|b| *b == b',').any(|tag| tag == want),
            FS_KEYWORD => value
                .windows(want.len())
                .any(|part| part.eq_ignore_ascii_case(want)),
            _ => value == want,
        }
    }
}

fn list(
    caller: &Arc<ProcessControlBlock>,
    cap: u64,
    args: &Args<'_>,
    out: &mut Vec<u8>,
) -> Outcome {
    page(caller, cap, args, &[], out)
}

fn query(
    caller: &Arc<ProcessControlBlock>,
    cap: u64,
    args: &Args<'_>,
    out: &mut Vec<u8>,
) -> Outcome {
    stats::inc(stats::FULL_QUERIES);
    let (filters, count) = parse_filters(args.bytes(2))?;
    page(caller, cap, args, &filters[..count], out)
}

fn parse_filters(mut input: &[u8]) -> Result<([Filter<'_>; 8], usize), isize> {
    let mut filters = [Filter {
        field: 0,
        value: None,
    }; 8];
    let mut count = 0;
    while !input.is_empty() {
        let filter = filters.get_mut(count).ok_or(EINVAL)?;
        let len = le_u16(input, 2).ok_or(EINVAL)? as usize;
        let data = input.get(4..4 + len).ok_or(EINVAL)?;
        filter.field = input[0];
        if !(FS_TYPE..=FS_NAME).contains(&filter.field) {
            return Err(EINVAL);
        }
        filter.value = match input[1] {
            0 if !data.is_empty() && data.len() <= 72 => Some(data),
            1 if data.is_empty() => None,
            _ => return Err(EINVAL),
        };
        count += 1;
        input = &input[4 + len..];
    }
    Ok((filters, count))
}

fn page(
    caller: &Arc<ProcessControlBlock>,
    cap: u64,
    args: &Args<'_>,
    filters: &[Filter<'_>],
    out: &mut Vec<u8>,
) -> Outcome {
    let after = args.number(0) as usize;
    let limit = args.number(1) as usize;
    if !(1..=MAX_PAGE).contains(&limit) {
        return Err(EINVAL);
    }
    with_catalog(|cat| {
        let access = scope(caller, cat, cap, Rights::FILE_QUERY)?;
        let owner_key = match &access {
            Scope::Owner(bytes) => Key::new(FS_OWNER, bytes),
            _ => None,
        };
        let mut ranges = [&[][..]; 9];
        let mut count = 0;
        for key in owner_key.into_iter().chain(filters.iter().filter_map(|f| {
            if matches!(f.field, FS_TYPE | FS_OWNER | FS_TAGS) {
                Key::new(f.field, f.value?)
            } else {
                None
            }
        })) {
            ranges[count] = cat.posting(key);
            count += 1;
        }
        let header = out.len();
        out.resize(header + 16, 0);
        let mut emitted = 0usize;
        let mut next = 0;
        let mut visit = |id: usize| {
            stats::inc(stats::FULL_QUERY_ROWS);
            if id <= after
                || ranges[..count]
                    .iter()
                    .any(|r| r.binary_search_by_key(&id, |p| p.1).is_err())
            {
                return false;
            }
            let Ok(row) = cat.row(id as u64) else {
                return false;
            };
            if !access.permits(&row) || !filters.iter().all(|f| f.matches(&row)) {
                return false;
            }
            stats::inc(stats::PREDICATE_ROWS);
            if emitted == limit {
                return true;
            }
            out.extend_from_slice(&row.0);
            emitted += 1;
            next = id;
            false
        };
        let more = match &access {
            Scope::Grant(id) => visit(*id as usize),
            Scope::Owner(_) => ranges[..count]
                .iter()
                .min_by_key(|r| r.len())
                .is_some_and(|r| r.iter().any(|(_, id)| visit(*id))),
        };
        out[header..header + 8]
            .copy_from_slice(&(if more { next as u64 } else { 0 }).to_le_bytes());
        out[header + 8..header + 16].copy_from_slice(&(emitted as u64).to_le_bytes());
        Ok(())
    })
}
