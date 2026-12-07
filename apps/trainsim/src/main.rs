//! La raíz de composición del simulador.

use trainsim::domain::line::Line;
use trainsim::domain::units::format_km;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let line = Line::madrid_sevilla()?;
    println!(
        "{}: {} km, {} estaciones, {} cantones por vía",
        line.name,
        format_km(line.length()),
        line.stations().len(),
        line.cantons().len()
    );
    Ok(())
}
