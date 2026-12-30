//! Adaptador de salida: el `Calendar` como fichero JSON (RF-11, §6).
//!
//! Solo se guardan la configuración y los `Mark`; fines de semana, días por defecto y verano
//! se calculan al resolver. [`decode`] y [`encode`] son puras; [`load`] y [`save`] hacen la E/S.
//!
//! - `KindDto` repite a propósito los nombres de `MarkKind`, porque son el formato del fichero; el
//!   dominio no conoce serde.
//! - `decode` valida a través de los constructores del dominio.
//! - Un campo desconocido es un error: el siguiente guardado lo borraría. `decode` mira antes la
//!   versión (`VersionDto`), para que un fichero de una versión posterior dé `DecodeError::Version` y
//!   no un campo desconocido.
//! - `load` devuelve un `Calendar` vacío si el fichero no existe.
//! - `weekend` y `reduced_days` son nombres de día en inglés; si faltan, toman el valor por
//!   defecto.
//! - `save` escribe `<fichero>.tmp` y lo renombra. Si la ruta es un enlace simbólico, lo hace junto
//!   al fichero al que apunta (`real_path`), para no sustituir el enlace. El temporal toma los
//!   permisos del fichero antes de tener contenido, y un fichero de solo lectura no se cambia
//!   (`writable_permissions`).
//! - `lock` bloquea el directorio del fichero mientras se lee, se cambia y se guarda, para que dos
//!   cambios a la vez no se pisen, tampoco en `<fichero>.tmp`. Se bloquea el directorio y no el
//!   fichero, porque `save` lo sustituye por otro, y así no queda un fichero de bloqueo.
//! - Escribe la versión 2 (`VERSION`), con `hours` en cada año. Lee también la 1: sus `hours` de la
//!   raíz se aplican a los años sin las suyas, y el primer cambio guarda el fichero en la versión
//!   2.

use std::ffi::OsString;
use std::fs::{self, File, OpenOptions, Permissions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use jiff::civil::Weekday;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::domain::{
    Calendar, DEFAULT_VACATION_QUOTA, DateRange, DomainError, Hours, Mark, MarkId, MarkKind, Shift,
    WEEK, parse_date,
};

/// La versión del formato que este programa escribe. Lee también las anteriores: la 1 tenía
/// unas `hours` comunes en la raíz, que se aplican a los años sin las suyas (RN-25).
pub const VERSION: u32 = 2;

/// El texto del fichero no es un calendario válido.
#[derive(Debug, Error)]
pub enum DecodeError {
    /// El texto no es JSON con los campos esperados.
    #[error("{0}")]
    Json(#[from] serde_json::Error),
    /// El fichero lo escribió otra versión.
    #[error("versión {0} no soportada; se esperaba la {VERSION} o anterior")]
    Version(u32),
    /// Un día de `weekend` o de `reduced_days` no es un nombre de día en inglés.
    #[error("día de la semana no válido: «{0}»; usa monday, tuesday… sunday")]
    Weekday(String),
    /// El contenido incumple una regla del dominio.
    #[error(transparent)]
    Domain(#[from] DomainError),
}

/// No se ha podido leer o escribir el fichero del calendario.
#[derive(Debug, Error)]
pub enum StoreError {
    /// Ha fallado la lectura.
    #[error("no se puede leer «{}»: {source}", path.display())]
    Read {
        /// El fichero.
        path: PathBuf,
        /// La causa.
        source: io::Error,
    },
    /// El contenido no es un calendario válido.
    #[error("el fichero «{}» no es válido: {source}", path.display())]
    Decode {
        /// El fichero.
        path: PathBuf,
        /// La causa.
        source: DecodeError,
    },
    /// Ha fallado la escritura.
    #[error("no se puede escribir «{}»: {source}", path.display())]
    Write {
        /// El fichero.
        path: PathBuf,
        /// La causa.
        source: io::Error,
    },
}

/// Solo la versión del fichero, sin mirar el resto.
#[derive(Debug, Deserialize)]
struct VersionDto {
    version: u32,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct FileDto {
    version: u32,
    #[serde(default = "default_weekend")]
    weekend: Vec<String>,
    #[serde(default = "default_reduced_days")]
    reduced_days: Vec<String>,
    /// Solo en la versión 1: las horas comunes a todos los años.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    hours: Option<HoursDto>,
    #[serde(default)]
    years: Vec<YearDto>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct HoursDto {
    laborable: f64,
    reducido: f64,
    laborable_verano: f64,
    reducido_verano: f64,
}

impl From<Hours> for HoursDto {
    fn from(hours: Hours) -> Self {
        Self {
            laborable: hours.of(Shift::Working),
            reducido: hours.of(Shift::Reduced),
            laborable_verano: hours.of(Shift::SummerWorking),
            reducido_verano: hours.of(Shift::SummerReduced),
        }
    }
}

impl HoursDto {
    const fn of(&self, shift: Shift) -> f64 {
        match shift {
            Shift::Working => self.laborable,
            Shift::Reduced => self.reducido,
            Shift::SummerWorking => self.laborable_verano,
            Shift::SummerReduced => self.reducido_verano,
        }
    }

    /// Las `Hours`, comprobando que cada valor esté entre 0 y 24 (RN-17).
    fn to_hours(&self) -> Result<Hours, DomainError> {
        Shift::ALL
            .into_iter()
            .try_fold(Hours::default(), |hours, shift| {
                hours.with(shift, self.of(shift))
            })
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct YearDto {
    year: i16,
    #[serde(default = "default_quota")]
    vacation_quota: u32,
    #[serde(default)]
    hours: Option<HoursDto>,
    #[serde(default)]
    marks: Vec<MarkDto>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct MarkDto {
    id: u32,
    kind: KindDto,
    from: String,
    to: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    description: Option<String>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum KindDto {
    Laborable,
    Reducido,
    Festivo,
    Vacaciones,
}

impl From<KindDto> for MarkKind {
    fn from(kind: KindDto) -> Self {
        match kind {
            KindDto::Laborable => Self::Working,
            KindDto::Reducido => Self::Reduced,
            KindDto::Festivo => Self::Holiday,
            KindDto::Vacaciones => Self::Vacation,
        }
    }
}

impl From<MarkKind> for KindDto {
    fn from(kind: MarkKind) -> Self {
        match kind {
            MarkKind::Working => Self::Laborable,
            MarkKind::Reduced => Self::Reducido,
            MarkKind::Holiday => Self::Festivo,
            MarkKind::Vacation => Self::Vacaciones,
        }
    }
}

fn weekday_names(days: &[Weekday]) -> Vec<String> {
    days.iter()
        .map(|day| weekday_name(*day).to_owned())
        .collect()
}

fn default_weekend() -> Vec<String> {
    weekday_names(Calendar::default().weekend())
}

fn default_reduced_days() -> Vec<String> {
    weekday_names(Calendar::default().reduced_days())
}

fn parse_weekdays(names: &[String]) -> Result<Vec<Weekday>, DecodeError> {
    names.iter().map(|name| parse_weekday(name)).collect()
}

const fn default_quota() -> u32 {
    DEFAULT_VACATION_QUOTA
}

const fn weekday_name(day: Weekday) -> &'static str {
    match day {
        Weekday::Monday => "monday",
        Weekday::Tuesday => "tuesday",
        Weekday::Wednesday => "wednesday",
        Weekday::Thursday => "thursday",
        Weekday::Friday => "friday",
        Weekday::Saturday => "saturday",
        Weekday::Sunday => "sunday",
    }
}

fn parse_weekday(name: &str) -> Result<Weekday, DecodeError> {
    WEEK.into_iter()
        .find(|day| weekday_name(*day) == name)
        .ok_or_else(|| DecodeError::Weekday(name.to_owned()))
}

impl TryFrom<MarkDto> for Mark {
    type Error = DomainError;

    fn try_from(dto: MarkDto) -> Result<Self, Self::Error> {
        Ok(Self {
            id: MarkId(dto.id),
            kind: dto.kind.into(),
            range: DateRange::new(parse_date(&dto.from)?, parse_date(&dto.to)?)?,
            description: dto.description,
        })
    }
}

impl From<&Mark> for MarkDto {
    fn from(mark: &Mark) -> Self {
        Self {
            id: mark.id.0,
            kind: mark.kind.into(),
            from: mark.range.from().to_string(),
            to: mark.range.to().to_string(),
            description: mark.description.clone(),
        }
    }
}

impl TryFrom<FileDto> for Calendar {
    type Error = DecodeError;

    fn try_from(dto: FileDto) -> Result<Self, Self::Error> {
        let weekend = parse_weekdays(&dto.weekend)?;
        let reduced_days = parse_weekdays(&dto.reduced_days)?;
        // Las de la raíz (versión 1) se comprueban aunque no haya años.
        let common = dto.hours.as_ref().map(HoursDto::to_hours).transpose()?;
        let base = Self::default()
            .with_weekend(&weekend)
            .with_reduced_days(&reduced_days);
        Ok(dto.years.into_iter().try_fold(base, |calendar, year| {
            let hours = year
                .hours
                .as_ref()
                .map(HoursDto::to_hours)
                .transpose()?
                .or(common)
                .unwrap_or_default();
            let calendar = calendar
                .with_year(year.year)?
                .with_quota(year.year, year.vacation_quota)?
                .with_year_hours(year.year, hours)?;
            year.marks.into_iter().try_fold(calendar, |calendar, mark| {
                calendar.restore_mark(mark.try_into()?)
            })
        })?)
    }
}

impl From<&Calendar> for FileDto {
    fn from(calendar: &Calendar) -> Self {
        Self {
            version: VERSION,
            weekend: weekday_names(calendar.weekend()),
            reduced_days: weekday_names(calendar.reduced_days()),
            hours: None,
            years: calendar
                .years()
                .iter()
                .map(|year| YearDto {
                    year: year.number(),
                    vacation_quota: year.vacation_quota(),
                    hours: Some(year.hours().into()),
                    marks: year.marks().iter().map(MarkDto::from).collect(),
                })
                .collect(),
        }
    }
}

/// Lee un calendario de un texto JSON, comprobando todas las reglas.
pub fn decode(text: &str) -> Result<Calendar, DecodeError> {
    let VersionDto { version } = serde_json::from_str(text)?;
    if !(1..=VERSION).contains(&version) {
        return Err(DecodeError::Version(version));
    }
    serde_json::from_str::<FileDto>(text)?.try_into()
}

/// Escribe un calendario como JSON indentado, terminado en salto de línea.
pub fn encode(calendar: &Calendar) -> Result<String, serde_json::Error> {
    serde_json::to_string_pretty(&FileDto::from(calendar)).map(|json| json + "\n")
}

/// Carga el calendario de `path`, o el calendario vacío por defecto si el fichero no existe.
pub fn load(path: &Path) -> Result<Calendar, StoreError> {
    match fs::read_to_string(path) {
        Ok(text) => decode(&text).map_err(|source| StoreError::Decode {
            path: path.to_owned(),
            source,
        }),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Calendar::default()),
        Err(source) => Err(StoreError::Read {
            path: path.to_owned(),
            source,
        }),
    }
}

/// El fichero que hay que escribir: `path` o, si es un enlace simbólico, su destino, aunque aún no
/// exista.
fn real_path(path: &Path) -> PathBuf {
    fs::canonicalize(path)
        .or_else(|_| {
            fs::read_link(path)
                .map(|target| path.parent().unwrap_or_else(|| Path::new("")).join(target))
        })
        .unwrap_or_else(|_| path.to_owned())
}

/// Espera a que ningún otro proceso esté cambiando un calendario del mismo directorio, y se lo
/// impide a los demás hasta que se suelta el valor devuelto. Hay que pedirlo antes de [`load`].
#[must_use = "el bloqueo se libera al soltar el valor"]
pub fn lock(path: &Path) -> Result<File, StoreError> {
    let real = real_path(path);
    let directory = real
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    File::open(directory)
        .and_then(|directory| directory.lock().map(|()| directory))
        .map_err(|source| StoreError::Write {
            path: path.to_owned(),
            source,
        })
}

/// Los permisos del fichero `path`, o nada si no existe. Falla si no se puede escribir en él: un
/// renombrado lo sustituiría aunque fuera de solo lectura.
fn writable_permissions(path: &Path) -> io::Result<Option<Permissions>> {
    match OpenOptions::new().write(true).open(path) {
        Ok(file) => file.metadata().map(|metadata| Some(metadata.permissions())),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

/// Escribe `text` en el fichero nuevo `path`, con `permissions` desde antes de tener contenido.
fn write_new(path: &Path, text: &str, permissions: Option<Permissions>) -> io::Result<()> {
    let mut file = File::create(path)?;
    if let Some(permissions) = permissions {
        file.set_permissions(permissions)?;
    }
    file.write_all(text.as_bytes())
}

/// Guarda el calendario en `path`, con los permisos que tuviera. Escribe un fichero temporal al
/// lado y lo renombra, así un fallo nunca deja un calendario a medio escribir (RN-13).
pub fn save(path: &Path, calendar: &Calendar) -> Result<(), StoreError> {
    let real = real_path(path);
    let temporary = PathBuf::from(
        [real.as_os_str(), ".tmp".as_ref()]
            .into_iter()
            .collect::<OsString>(),
    );
    encode(calendar)
        .map_err(io::Error::other)
        .and_then(|json| write_new(&temporary, &json, writable_permissions(&real)?))
        .and_then(|()| fs::rename(&temporary, &real))
        .map_err(|source| StoreError::Write {
            path: path.to_owned(),
            source,
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::Year;
    use crate::domain::fixtures::LOCAL_HOLIDAY;
    use crate::domain::fixtures::{date, marked};

    /// El ejemplo de la §6 de los requisitos, leído del documento: si el ejemplo deja de ser un
    /// fichero válido, este test falla.
    const REQUIREMENTS: &str = include_str!("../../requisitos-calendario-laboral.md");

    fn example() -> &'static str {
        REQUIREMENTS
            .split_once("```json\n")
            .and_then(|(_, rest)| rest.split_once("```"))
            .map_or("", |(json, _)| json)
    }

    fn temp_path(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("calendario-{}-{name}.json", std::process::id()))
    }

    #[test]
    fn rf_11_reads_the_example_of_the_requirements() {
        let calendar = decode(example()).expect("valid example");
        let marks: Vec<Mark> = calendar.marks().cloned().collect();
        assert_eq!(calendar.weekend(), [Weekday::Saturday, Weekday::Sunday]);
        assert_eq!(calendar.reduced_days(), [Weekday::Friday]);
        assert_eq!(
            calendar
                .year(2026)
                .map(|year| (year.vacation_quota(), year.hours())),
            Ok((25, Hours::default()))
        );
        assert_eq!(
            marks,
            [
                Mark {
                    id: MarkId(1),
                    kind: MarkKind::Holiday,
                    range: DateRange::day(date(2026, 3, 3)),
                    description: Some(LOCAL_HOLIDAY.to_owned()),
                },
                Mark {
                    id: MarkId(2),
                    kind: MarkKind::Vacation,
                    range: DateRange::new(date(2026, 6, 5), date(2026, 6, 12)).expect("range"),
                    description: None,
                },
            ]
        );
    }

    #[test]
    fn rf_11_encoding_and_decoding_gives_the_same_calendar() {
        let calendar = marked(&[
            (MarkKind::Holiday, "2026-03-03", "2026-03-03"),
            (MarkKind::Reduced, "2026-12-24", "2026-12-24"),
            (MarkKind::Working, "2026-12-18", "2026-12-18"),
        ])
        .with_weekend(&[Weekday::Friday, Weekday::Saturday])
        .with_reduced_days(&[Weekday::Monday, Weekday::Thursday])
        .with_shift_hours(2026, Shift::SummerReduced, 5.5)
        .and_then(|calendar| calendar.with_quota(2026, 23))
        .and_then(|calendar| calendar.with_year(2027))
        .and_then(|calendar| calendar.with_shift_hours(2027, Shift::Working, 8.0))
        .expect("calendar");
        let json = encode(&calendar).expect("encoded");
        assert_eq!(decode(&json).ok(), Some(calendar));
        assert!(json.ends_with("}\n"), "{json}");
        assert!(
            json.contains("\"reduced_days\": [\n    \"monday\",\n    \"thursday\"\n  ]"),
            "{json}"
        );
        assert!(!json.contains("description"), "{json}");
        assert!(json.starts_with("{\n  \"version\": 2,"), "{json}");
    }

    #[test]
    fn rn_25_version_1_common_hours_apply_to_every_year() {
        let calendar = decode(
            r#"{ "version": 1,
                 "hours": { "laborable": 8, "reducido": 7, "laborable_verano": 7.5, "reducido_verano": 5 },
                 "years": [{ "year": 2026 }, { "year": 2027 }] }"#,
        )
        .expect("version 1");
        let expected = Hours::default()
            .with(Shift::Working, 8.0)
            .and_then(|hours| hours.with(Shift::Reduced, 7.0))
            .and_then(|hours| hours.with(Shift::SummerWorking, 7.5))
            .and_then(|hours| hours.with(Shift::SummerReduced, 5.0))
            .expect("hours");
        [2026, 2027].into_iter().for_each(|number| {
            assert_eq!(
                calendar.year(number).map(Year::hours),
                Ok(expected),
                "{number}"
            );
        });
        let json = encode(&calendar).expect("encoded");
        assert!(
            json.contains("\"version\": 2"),
            "se guarda en la versión 2: {json}"
        );
        assert_eq!(decode(&json).ok(), Some(calendar));
    }

    #[test]
    fn rf_11_missing_fields_take_the_defaults() {
        let calendar = decode(r#"{ "version": 2, "years": [{ "year": 2026 }] }"#).expect("valid");
        assert_eq!(calendar.weekend(), [Weekday::Saturday, Weekday::Sunday]);
        assert_eq!(calendar.year(2026).map(Year::hours), Ok(Hours::default()));
        assert_eq!(
            calendar.year(2026).map(|year| year.vacation_quota()),
            Ok(25)
        );
    }

    #[test]
    fn rn_01_rn_02_rn_03_invalid_files_are_rejected() {
        let mark = |kind: &str, from: &str, to: &str| {
            format!(
                r#"{{ "version": 1, "years": [{{ "year": 2026, "marks": [{{ "id": 1, "kind": "{kind}", "from": "{from}", "to": "{to}" }}] }}] }}"#
            )
        };
        [
            ("{".to_owned(), "EOF while parsing an object at line 1 column 1"),
            (
                r#"{ "version": 3, "new": 1 }"#.to_owned(),
                "versión 3 no soportada; se esperaba la 2 o anterior",
            ),
            (
                r#"{ "version": 1, "weekend": ["sabado"] }"#.to_owned(),
                "día de la semana no válido: «sabado»; usa monday, tuesday… sunday",
            ),
            (
                r#"{ "version": 1, "reduced_days": ["viernes"] }"#.to_owned(),
                "día de la semana no válido: «viernes»; usa monday, tuesday… sunday",
            ),
            (
                r#"{ "version": 1, "hours": { "laborable": 30, "reducido": 6, "laborable_verano": 8.5, "reducido_verano": 6 } }"#
                    .to_owned(),
                "horas no válidas: 30; deben estar entre 0 y 24",
            ),
            (
                r#"{ "version": 2, "years": [{ "year": 2026, "hours": { "laborable": 8, "reducido": -1, "laborable_verano": 8.5, "reducido_verano": 6 } }] }"#
                    .to_owned(),
                "horas no válidas: -1; deben estar entre 0 y 24",
            ),
            (
                r#"{ "version": 1, "years": [{ "year": 2026 }, { "year": 2026 }] }"#.to_owned(),
                "el año 2026 ya existe en el calendario",
            ),
            (
                mark("festivo", "2026-02-30", "2026-02-30"),
                "fecha no válida: «2026-02-30»; usa el formato AAAA-MM-DD con una fecha que exista",
            ),
            (
                mark("festivo", "2026-03-05", "2026-03-03"),
                "rango no válido: 2026-03-05 es posterior a 2026-03-03",
            ),
            (
                mark("festivo", "2027-03-03", "2027-03-03"),
                "el año 2027 no existe en el calendario; añádelo con «calendario add-year 2027»",
            ),
            (
                mark("nocturna", "2026-03-03", "2026-03-03"),
                "unknown variant `nocturna`, expected one of `laborable`, `reducido`, `festivo`, `vacaciones` at line 1 column 81",
            ),
        ]
        .into_iter()
        .for_each(|(text, message)| {
            assert_eq!(
                decode(&text).map_err(|error| error.to_string()).err().as_deref(),
                Some(message),
                "{text}"
            );
        });
    }

    #[test]
    fn rf_11_unknown_fields_are_rejected_instead_of_lost() {
        [
            ("file", r#"{ "version": 2, "reduced_day": ["monday"] }"#, "reduced_day"),
            (
                "year",
                r#"{ "version": 2, "years": [{ "year": 2026, "vacation_cuota": 10 }] }"#,
                "vacation_cuota",
            ),
            (
                "hours",
                r#"{ "version": 2, "years": [{ "year": 2026, "hours": { "laborable": 8, "reducido": 6, "laborable_verano": 8, "reducido_verano": 6, "noche": 5 } }] }"#,
                "noche",
            ),
            (
                "mark",
                r#"{ "version": 2, "years": [{ "year": 2026, "marks": [{ "id": 1, "kind": "festivo", "from": "2026-03-03", "to": "2026-03-03", "desc": "x" }] }] }"#,
                "desc",
            ),
        ]
        .into_iter()
        .for_each(|(case, text, field)| {
            let error = decode(text).map_err(|error| error.to_string()).err();
            assert!(
                error.as_ref().is_some_and(
                    |error| error.starts_with(&format!("unknown field `{field}`, expected "))
                ),
                "{case}: {error:?}"
            );
        });
    }

    #[test]
    fn rf_11_saves_and_loads_a_file() {
        let path = temp_path("roundtrip");
        let calendar = marked(&[(MarkKind::Holiday, "2026-03-03", "2026-03-03")]);
        assert!(save(&path, &calendar).is_ok());
        assert_eq!(load(&path).ok(), Some(calendar));
        let leftovers = fs::exists(PathBuf::from(format!("{}.tmp", path.display())));
        assert_eq!(leftovers.ok(), Some(false));
        assert!(fs::remove_file(&path).is_ok());
    }

    #[cfg(unix)]
    #[test]
    fn rf_11_saving_keeps_the_permissions_and_respects_a_read_only_file() {
        use std::os::unix::fs::PermissionsExt;

        let path = temp_path("permissions");
        let changed = marked(&[(MarkKind::Holiday, "2026-03-03", "2026-03-03")]);
        [(0o600, true), (0o640, true), (0o444, false)]
            .into_iter()
            .for_each(|(mode, saved)| {
                assert!(save(&path, &Calendar::default()).is_ok(), "{mode:o}");
                assert!(
                    fs::set_permissions(&path, Permissions::from_mode(mode)).is_ok(),
                    "{mode:o}"
                );
                assert_eq!(save(&path, &changed).is_ok(), saved, "{mode:o}");
                assert_eq!(
                    fs::metadata(&path)
                        .map(|metadata| metadata.permissions().mode() & 0o777)
                        .ok(),
                    Some(mode)
                );
                let expected = if saved {
                    changed.clone()
                } else {
                    Calendar::default()
                };
                assert_eq!(load(&path).ok(), Some(expected), "{mode:o}");
                assert!(fs::remove_file(&path).is_ok(), "{mode:o}");
            });
    }

    #[cfg(unix)]
    #[test]
    fn rf_11_saving_through_a_symbolic_link_changes_its_target() {
        let calendar = marked(&[(MarkKind::Holiday, "2026-03-03", "2026-03-03")]);
        [("existing", true), ("not-yet", false)]
            .into_iter()
            .for_each(|(case, exists)| {
                let target = temp_path(&format!("target-{case}"));
                let link = temp_path(&format!("link-{case}"));
                if exists {
                    assert!(save(&target, &Calendar::default()).is_ok(), "{case}");
                }
                // El destino es relativo al directorio del enlace.
                let relative = target.file_name().expect("file name");
                assert!(
                    std::os::unix::fs::symlink(relative, &link).is_ok(),
                    "{case}"
                );
                assert!(save(&link, &calendar).is_ok(), "{case}");
                assert!(link.is_symlink(), "{case}");
                assert_eq!(load(&target).ok(), Some(calendar.clone()), "{case}");
                assert!(fs::remove_file(&link).is_ok(), "{case}");
                assert!(fs::remove_file(&target).is_ok(), "{case}");
            });
    }

    #[test]
    fn rf_11_a_missing_file_is_an_empty_calendar() {
        assert_eq!(load(&temp_path("missing")).ok(), Some(Calendar::default()));
    }

    #[test]
    fn store_errors_name_the_file() {
        let directory = std::env::temp_dir();
        let unreadable = load(&directory).map_err(|error| error.to_string());
        assert!(
            unreadable
                .as_ref()
                .err()
                .is_some_and(|message| message.starts_with("no se puede leer «")),
            "{unreadable:?}"
        );
        let path = temp_path("invalid");
        assert!(fs::write(&path, "{ \"version\": 9 }").is_ok());
        let invalid = load(&path).map_err(|error| error.to_string());
        assert_eq!(
            invalid.err(),
            Some(format!(
                "el fichero «{}» no es válido: versión 9 no soportada; se esperaba la 2 o anterior",
                path.display()
            ))
        );
        assert!(fs::remove_file(&path).is_ok());
        let unwritable = save(
            &directory.join("no-existe").join("x.json"),
            &Calendar::default(),
        )
        .map_err(|error| error.to_string());
        assert!(
            unwritable
                .err()
                .is_some_and(|message| message.starts_with("no se puede escribir «")),
        );
    }
}
