use super::BlockDevice;
use crate::drivers::bus::virtio::VirtioHal;
use crate::sync::UPIntrFreeCell;
use virtio_drivers::{VirtIOBlk, VirtIOHeader};

#[allow(unused)]
const VIRTIO0: usize = 0x10008000;

pub struct VirtIOBlock {
    virtio_blk: UPIntrFreeCell<VirtIOBlk<'static, VirtioHal>>,
}

impl BlockDevice for VirtIOBlock {
    fn read_block(&self, block_id: usize, buf: &mut [u8]) {
        // Easy-FS holds spin locks during I/O. A context switch would strand the lock owner.
        self.virtio_blk.exclusive_session(|blk| {
            blk.read_block(block_id, buf).expect("virtio block read");
            blk.ack_interrupt();
        });
    }
    fn write_block(&self, block_id: usize, buf: &[u8]) {
        self.virtio_blk.exclusive_session(|blk| {
            blk.write_block(block_id, buf).expect("virtio block write");
            blk.ack_interrupt();
        });
    }
    fn handle_irq(&self) {
        self.virtio_blk.exclusive_access().ack_interrupt();
    }
}

impl VirtIOBlock {
    pub fn new() -> Self {
        let virtio_blk = unsafe {
            UPIntrFreeCell::new(
                VirtIOBlk::<VirtioHal>::new(&mut *(VIRTIO0 as *mut VirtIOHeader)).unwrap(),
            )
        };
        Self { virtio_blk }
    }
}
