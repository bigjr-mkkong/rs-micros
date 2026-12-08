#[macro_export]
macro_rules! Sprint
{
    ($($args:tt)+) => ({
        use core::fmt::Write;
        let _ = write!($crate::S_UART.lock(), $($args)+);
    });
}

#[macro_export]
macro_rules! Sprintln
{
    () => ({
        $crate::Sprint!("\r\n")
    });

    ($fmt:expr) => ({
        $crate::Sprint!(concat!($fmt, "\r\n"))
    });

    ($fmt:expr, $($args:tt)+) => ({
        $crate::Sprint!(concat!($fmt, "\r\n"), $($args)+)
    });

}
