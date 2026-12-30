//! La raíz de composición: lee las opciones, arranca los actores y sirve el puesto de mando.

use std::io;
use std::net::SocketAddr;
use std::process::ExitCode;
use std::sync::Arc;

use anyhow::Context;
use clap::Parser;
use jiff::Timestamp;
use trainsim::console::print_line;
use trainsim::domain::line::LineId;
use trainsim::domain::train::DriverParams;
use trainsim::runtime::clock::TimeFactor;
use trainsim::runtime::{Config, start};
use trainsim::web;

/// Simulador de puesto de mando de una línea: Madrid – Sevilla o Madrid – Valencia.
#[derive(Debug, Parser)]
#[command(version)]
struct Args {
    /// La línea: `madrid-sevilla` (convencional, con PZB) o `madrid-valencia` (alta velocidad, con
    /// ETCS 2).
    #[arg(long, default_value = "madrid-sevilla")]
    line: LineId,
    /// Dirección en la que escucha la web.
    #[arg(long, default_value = "127.0.0.1:8080")]
    address: SocketAddr,
    /// Factor de tiempo inicial: 1, 2, 5, 10 o 50.
    #[arg(long, default_value = "1")]
    factor: TimeFactor,
    /// Semilla del tráfico automático; por omisión, la hora de arranque.
    #[arg(long)]
    seed: Option<u64>,
    /// Arranca con el tráfico automático activo.
    #[arg(long)]
    traffic: bool,
}

/// Sale con 1 si no puede escuchar en la dirección, y con 0 tras cerrar por orden con Ctrl+C o
/// SIGTERM (IMP-15); clap sale con 2 si los argumentos no son válidos.
#[tokio::main]
async fn main() -> ExitCode {
    match run(Args::parse()).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: {error:#}");
            ExitCode::FAILURE
        }
    }
}

async fn run(args: Args) -> anyhow::Result<()> {
    let line = args
        .line
        .build()
        .context("la geometría de la línea no es válida")?;
    let now = Timestamp::now();
    let seed = args.seed.unwrap_or_else(|| now.as_second().unsigned_abs());
    let listener = tokio::net::TcpListener::bind(args.address)
        .await
        .with_context(|| format!("no se puede escuchar en {}", args.address))?;
    let handles = Arc::new(start(Config {
        line: Arc::new(line),
        start: now,
        factor: args.factor,
        seed,
        traffic: args.traffic,
        params: DriverParams::default(),
    }));
    print_line(
        &mut io::stdout(),
        &format!(
            "Puesto de mando en http://{} (semilla {seed}); Ctrl+C para salir",
            args.address
        ),
    )?;
    web::serve(listener, handles, async {
        stop_signal().await;
        // Solo informa: si no se puede escribir, el cierre sigue.
        let _ = print_line(&mut io::stdout(), "Cerrando…");
    })
    .await
    .context("el servidor web ha fallado")?;
    print_line(&mut io::stdout(), "Cerrado")?;
    Ok(())
}

/// Espera a Ctrl+C o, en Unix, a SIGTERM (`kill`). Si no se puede esperar a una señal, esa no
/// para el servidor.
async fn stop_signal() {
    let interrupt = async {
        if tokio::signal::ctrl_c().await.is_err() {
            std::future::pending::<()>().await;
        }
    };
    #[cfg(unix)]
    let terminate = async {
        use tokio::signal::unix::{SignalKind, signal};
        match signal(SignalKind::terminate()) {
            Ok(mut signals) => {
                signals.recv().await;
            }
            Err(_) => std::future::pending::<()>().await,
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();
    tokio::select! {
        () = interrupt => {}
        () = terminate => {}
    }
}
