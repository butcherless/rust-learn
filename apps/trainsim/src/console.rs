//! Lo que el programa escribe en la consola.

use std::io::{self, ErrorKind, Write};

/// Escribe una línea en `out`. Que el lector cierre la tubería, como `head`, no es un error: quien
/// la escribe sigue con su trabajo, mientras que `println!` lo cortaría con un `panic`.
pub fn print_line(out: &mut impl Write, line: &str) -> io::Result<()> {
    match writeln!(out, "{line}").and_then(|()| out.flush()) {
        Err(error) if error.kind() == ErrorKind::BrokenPipe => Ok(()),
        result => result,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Una salida que siempre falla con este tipo de error.
    struct Failing(ErrorKind);

    impl Write for Failing {
        fn write(&mut self, _: &[u8]) -> io::Result<usize> {
            Err(self.0.into())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn only_a_closed_pipe_is_not_an_error() {
        let mut out = Vec::new();
        assert!(print_line(&mut out, "línea").is_ok());
        assert_eq!(out, "línea\n".as_bytes());
        [
            (ErrorKind::BrokenPipe, Ok(())),
            (ErrorKind::StorageFull, Err(ErrorKind::StorageFull)),
        ]
        .into_iter()
        .for_each(|(kind, expected)| {
            let result = print_line(&mut Failing(kind), "línea").map_err(|error| error.kind());
            assert_eq!(result, expected, "{kind:?}");
        });
    }
}
