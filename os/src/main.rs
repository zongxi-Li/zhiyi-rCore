#![no_std]
#![no_main]

macro_rules! linker_symbol_addr {
    ($symbol:path) => {
        ($symbol as *const ()).addr()
    };
}

//use crate::drivers::{GPU_DEVICE, KEYBOARD_DEVICE, MOUSE_DEVICE, INPUT_CONDVAR};
use crate::drivers::{GPU_DEVICE, KEYBOARD_DEVICE, MOUSE_DEVICE};
extern crate alloc;

#[macro_use]
extern crate bitflags;

use log::*;

#[path = "boards/qemu.rs"]
mod board;

#[macro_use]
mod console;
mod agent;
mod agent_domain;
mod agent_fs;
mod agent_loop;
#[path = "../../abi/agent_runtime.rs"]
mod agent_runtime_abi;
mod agent_wait;
mod agent_snapshot;
mod agent_watch;
mod capability;
#[path = "../../abi/agent_collab.rs"]
mod collab;
mod config;
mod context_path;
#[path = "../../abi/context_path.rs"]
mod context_path_abi;
mod device_tree;
mod drivers;
mod fs;
mod lang_items;
mod logging;
mod mm;
mod net;
pub mod p11_stats;
mod sbi;
mod sync;
mod syscall;
mod task;
mod timer;
mod tool_runtime;
mod trap;

use crate::drivers::chardev::CharDevice;
use crate::drivers::chardev::UART;

core::arch::global_asm!(include_str!("entry.asm"));

fn clear_bss() {
    unsafe extern "C" {
        safe fn sbss();
        safe fn ebss();
    }
    unsafe {
        core::slice::from_raw_parts_mut(
            linker_symbol_addr!(sbss) as *mut u8,
            linker_symbol_addr!(ebss) - linker_symbol_addr!(sbss),
        )
        .fill(0);
    }
}

#[unsafe(no_mangle)]
pub fn rust_main(_hart_id: usize, dtb_pa: usize) -> ! {
    clear_bss();
    mm::init();
    UART.init();
    logging::init();
    device_tree::init(dtb_pa);
    info!("KERN: init gpu");
    let _gpu = GPU_DEVICE.clone();
    info!("KERN: init keyboard");
    let _keyboard = KEYBOARD_DEVICE.clone();
    info!("KERN: init mouse");
    let _mouse = MOUSE_DEVICE.clone();
    info!("KERN: init trap");
    trap::init();
    trap::enable_timer_interrupt();
    timer::set_next_trigger();
    board::device_init();
    fs::list_apps();
    task::add_initproc();
    #[cfg(feature = "oscode")]
    {
        let binary = fs::open_file("oscode_bridge", fs::OpenFlags::RDONLY)
            .expect("oscode_bridge executable")
            .read_elf().expect("oscode_bridge ELF");
        let config = agent::AgentProcessConfig {
            agent_type: agent::AgentType::General,
            context_pages: agent::DEFAULT_CONTEXT_PAGES,
            bridge_boot_id: Some(board::boot_time_ns()),
        };
        assert!(task::ProcessControlBlock::new_agent(&binary, config, task::INITPROC.clone()).is_ok());
        console::reserve_uart_for_bridge();
    }
    task::run_tasks();
    panic!("Unreachable in rust_main!");
}
