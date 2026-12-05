use crate::drivers::chardev::CharDevice;
use crate::drivers::chardev::UART;
use core::fmt::{self, Write};

#[cfg(feature = "oscode")]
static QUIET: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

#[cfg(feature = "oscode")]
pub fn reserve_uart_for_bridge() {
    QUIET.store(true, core::sync::atomic::Ordering::Relaxed);
}

struct Stdout;

impl Write for Stdout {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        for byte in s.bytes() {
            UART.write(byte);
        }
        Ok(())
    }
}

pub fn print(args: fmt::Arguments) {
    #[cfg(feature = "oscode")]
    if QUIET.load(core::sync::atomic::Ordering::Relaxed) {
        return;
    }
    Stdout.write_fmt(args).unwrap();
}

#[macro_export]
macro_rules! print {
    ($fmt: literal $(, $($arg: tt)+)?) => {
        $crate::console::print(format_args!($fmt $(, $($arg)+)?))
    }
}

#[macro_export]
macro_rules! println {
    ($fmt: literal $(, $($arg: tt)+)?) => {
        $crate::console::print(format_args!(concat!($fmt, "\n") $(, $($arg)+)?))
    }
}
