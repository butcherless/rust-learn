//! La raíz de composición: lee las opciones, arranca los actores y sirve el puesto de mando.

use std::net::SocketAddr;
use std::process::ExitCode;
use std::sync::Arc;

use anyhow::Context;
use clap::Parser;
use jiff::Timestamp;
use trainsim::domain::line::Line;
use trainsim::domain::train::DriverParams;
use trainsim::runtime::clock::FACTORS;
use trainsim::runtime::{Config, start};
use trainsim::web;

/// Simulador de puesto de mando de la línea Madrid – Sevilla.
#[derive(Debug, Parser)]
#[command(version)]
struct Args {
    /// Dirección en la que escucha la web.
    #[arg(long, default_value = "127.0.0.1:8080")]
    direccion: SocketAddr,
    /// Factor de tiempo inicial: 1, 2, 5, 10 o 50.
    #[arg(long, default_value_t = 1.0, value_parser = factor)]
    factor: f64,
    /// Semilla del tráfico automático; por omisión, la hora de arranque.
    #[arg(long)]
    semilla: Option<u64>,
    /// Arranca con el tráfico automático activo.
    #[arg(long)]
    trafico: bool,
}

fn factor(text: &str) -> Result<f64, String> {
    text.parse::<f64>()
        .ok()
        .filter(|f| FACTORS.contains(f))
        .ok_or_else(|| String::from("debe ser 1, 2, 5, 10 o 50"))
}

/// Sale con 1 si no puede escuchar en la dirección, y con 0 al pulsar Ctrl+C; clap sale con 2 si
/// los argumentos no son válidos.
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
    let line = Line::madrid_sevilla().context("la geometría de la línea no es válida")?;
    let now = Timestamp::now();
    let seed = args
        .semilla
        .unwrap_or_else(|| now.as_second().unsigned_abs());
    let handles = Arc::new(start(Config {
        line: Arc::new(line),
        start: now,
        factor: args.factor,
        seed,
        traffic: args.trafico,
        params: DriverParams::default(),
    }));
    let listener = tokio::net::TcpListener::bind(args.direccion)
        .await
        .with_context(|| format!("no se puede escuchar en {}", args.direccion))?;
    println!(
        "Puesto de mando en http://{} (semilla {seed}); Ctrl+C para salir",
        args.direccion
    );
    web::serve(listener, handles, async {
        // Si no se puede esperar a Ctrl+C, el servidor sigue hasta que lo maten.
        if tokio::signal::ctrl_c().await.is_err() {
            std::future::pending::<()>().await;
        }
    })
    .await
    .context("el servidor web ha fallado")
}
