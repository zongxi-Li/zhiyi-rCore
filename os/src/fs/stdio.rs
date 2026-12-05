use super::File;
use crate::drivers::chardev::CharDevice;
use crate::drivers::chardev::UART;
use crate::mm::UserBuffer;

pub struct Stdin;
pub struct Stdout;

#[cfg(feature = "oscode")]
pub struct NullStdio;

#[cfg(feature = "oscode")]
impl File for NullStdio {
    fn readable(&self) -> bool { true }
    fn writable(&self) -> bool { true }
    fn read(&self, _: UserBuffer) -> usize { 0 }
    fn write(&self, buf: UserBuffer) -> usize { buf.len() }
}

impl File for Stdin {
    fn readable(&self) -> bool {
        true
    }
    fn writable(&self) -> bool {
        false
    }
    fn read(&self, mut user_buf: UserBuffer) -> usize {
        if user_buf.len() == 0 { return 0; }
        //println!("before UART.read() in Stdin::read()");
        let ch = UART.read();
        unsafe {
            user_buf.buffers[0].as_mut_ptr().write_volatile(ch);
        }
        1
    }
    fn write(&self, _user_buf: UserBuffer) -> usize {
        panic!("Cannot write to stdin!");
    }
}

impl File for Stdout {
    fn readable(&self) -> bool {
        false
    }
    fn writable(&self) -> bool {
        true
    }
    fn read(&self, _user_buf: UserBuffer) -> usize {
        panic!("Cannot read from stdout!");
    }
    fn write(&self, user_buf: UserBuffer) -> usize {
        for buffer in &user_buf.buffers {
            for &byte in buffer.iter() {
                UART.write(byte);
            }
        }
        user_buf.len()
    }
}
