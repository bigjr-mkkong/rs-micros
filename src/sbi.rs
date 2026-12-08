use core::arch::asm;

const BASE: usize = 0x10;
const TIME: usize = 0x5449_4d45;
const HSM: usize = 0x4853_4d;

fn call(extension: usize, function: usize, args: [usize; 3]) -> Result<usize, isize> {
    let error: isize;
    let value: usize;
    unsafe {
        asm!(
            "ecall",
            inlateout("a0") args[0] => error,
            inlateout("a1") args[1] => value,
            in("a2") args[2],
            in("a6") function,
            in("a7") extension,
            options(nostack),
        );
    }
    if error == 0 {
        Ok(value)
    } else {
        Err(error)
    }
}

pub fn check_extensions() {
    for (extension, name) in [(TIME, "TIME"), (HSM, "HSM")] {
        assert!(
            matches!(call(BASE, 3, [extension, 0, 0]), Ok(value) if value != 0),
            "SBI {name} extension is required"
        );
    }
}

pub fn set_timer(deadline: u64) {
    call(TIME, 0, [deadline as usize, 0, 0])
        .unwrap_or_else(|error| panic!("SBI set_timer failed: {error}"));
}

pub unsafe fn start_hart(hart: usize, entry: usize, opaque: usize) {
    call(HSM, 0, [hart, entry, opaque])
        .unwrap_or_else(|error| panic!("SBI hart_start({hart}) failed: {error}"));
}
