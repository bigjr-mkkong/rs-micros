use crate::cpu::{self, TrapFrame};
use crate::irq::{int_request, int_type};
use crate::plic;
use crate::{Sprintln, IRQ_BUFFER, PLIC, S_UART};

fn breakpoint_resume_pc(pc: usize) -> usize {
    // C.EBREAK is 16 bits; the regular EBREAK encoding is 32 bits.
    let instruction = unsafe { (pc as *const u16).read_volatile() };
    pc + if instruction & 0b11 == 0b11 { 4 } else { 2 }
}

fn supervisor_core_dump(
    description: &str,
    hart: usize,
    xepc: usize,
    xtval: usize,
    xstatus: usize,
) -> ! {
    Sprintln!(
        "S-mode {} at CPU#{}\n\
         >>>>>>Core Dump<<<<<<\n\
         ---------------------\n\
         xepc: 0x{:x}\n\
         xtval: 0x{:x}\n\
         xstatus: 0x{:x}\n\
         satp: 0x{:x}\n\
         ---------------------",
        description,
        hart,
        xepc,
        xtval,
        xstatus,
        cpu::satp_read()
    );
    panic!("fatal S-mode trap");
}

unsafe fn supervisor_external_interrupt(hart: usize) {
    let current_ctx = plic::id2plic_ctx(hart);
    let extint_id = PLIC.claim(&current_ctx).unwrap_or(0);

    // A claim value of zero means another enabled target won the claim or no
    // interrupt remains pending. There is nothing to complete in that case.
    if extint_id == 0 {
        return;
    }

    let data = match extint_id {
        10 => S_UART.lock().get().map(|ch| ch as usize),
        _ => None,
    };

    PLIC.complete(&current_ctx, extint_id)
        .unwrap_or_else(|_| panic!("failed to complete PLIC interrupt"));

    if extint_id != 10 {
        panic!("Unsupported extint: #{} on CPU#{}", extint_id, hart);
    }

    if !IRQ_BUFFER.is_full(hart).unwrap_or(true) {
        let mut new_irq_req = int_request::new();
        new_irq_req.set_typ(int_type::EXTERNAL);
        new_irq_req.set_extint_id(extint_id);
        new_irq_req.set_cpuid(hart);
        new_irq_req.set_data(data);

        IRQ_BUFFER
            .push_req(new_irq_req, hart)
            .unwrap_or_else(|_| panic!("failed to queue external interrupt"));
        crate::sem_uart.signal();
    }
}

#[no_mangle]
extern "C" fn s_trap(
    xepc: usize,
    xtval: usize,
    xcause: usize,
    hart: usize,
    xstatus: usize,
    frame: &mut TrapFrame,
) -> usize {
    let is_async = xcause >> (usize::BITS - 1) == 1;
    let cause_num = xcause & 0xfff;
    let mut pc_ret = xepc;

    assert_eq!(
        frame.cpuid, hart,
        "S-mode trap entered with the wrong per-hart frame"
    );

    if is_async {
        match cause_num {
            1 => supervisor_core_dump(
                "software interrupt (no SSIP source is configured)",
                hart,
                xepc,
                xtval,
                xstatus,
            ),
            5 => crate::clock::interrupt(hart),
            9 => unsafe { supervisor_external_interrupt(hart) },
            _ => supervisor_core_dump("unhandled asynchronous trap", hart, xepc, xtval, xstatus),
        }
    } else {
        match cause_num {
            0 => supervisor_core_dump(
                "instruction-address-misaligned exception",
                hart,
                xepc,
                xtval,
                xstatus,
            ),
            1 => supervisor_core_dump(
                "instruction-access-fault exception",
                hart,
                xepc,
                xtval,
                xstatus,
            ),
            2 => supervisor_core_dump("illegal-instruction exception", hart, xepc, xtval, xstatus),
            3 => pc_ret = breakpoint_resume_pc(xepc),
            4 => supervisor_core_dump(
                "load-address-misaligned exception",
                hart,
                xepc,
                xtval,
                xstatus,
            ),
            5 => supervisor_core_dump("load-access-fault exception", hart, xepc, xtval, xstatus),
            6 => supervisor_core_dump(
                "store/AMO-address-misaligned exception",
                hart,
                xepc,
                xtval,
                xstatus,
            ),
            7 => supervisor_core_dump(
                "store/AMO-access-fault exception",
                hart,
                xepc,
                xtval,
                xstatus,
            ),
            8 => {
                Sprintln!("E-call from User mode at CPU#{}", hart);
                pc_ret += 4;
            }
            9 => {
                supervisor_core_dump(
                    "unexpected delegated supervisor ecall",
                    hart,
                    xepc,
                    xtval,
                    xstatus,
                );
            }
            12 => supervisor_core_dump(
                "instruction-page-fault exception",
                hart,
                xepc,
                xtval,
                xstatus,
            ),
            13 => supervisor_core_dump("load-page-fault exception", hart, xepc, xtval, xstatus),
            15 => supervisor_core_dump("store-page-fault exception", hart, xepc, xtval, xstatus),
            _ => supervisor_core_dump("unhandled synchronous trap", hart, xepc, xtval, xstatus),
        }
    }

    pc_ret
}
