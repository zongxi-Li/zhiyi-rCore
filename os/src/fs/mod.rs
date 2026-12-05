mod inode;
mod pipe;
mod stdio;

use crate::mm::UserBuffer;

pub trait File: Send + Sync {
    fn readable(&self) -> bool;
    fn writable(&self) -> bool;
    fn read(&self, buf: UserBuffer) -> usize;
    fn write(&self, buf: UserBuffer) -> usize;
}

pub use inode::{OpenFlags, list_apps, open_file};
pub(crate) use inode::ROOT_INODE;
pub use pipe::make_pipe;
pub use stdio::{Stdin, Stdout};
#[cfg(feature = "oscode")]
pub use stdio::NullStdio;
