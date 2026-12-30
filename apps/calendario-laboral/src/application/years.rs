//! Casos de uso de los `Year`: añadir, con los festivos de otro, y eliminar (RF-01, RF-19, RF-20).

use super::*;

/// Añade el año y, con `holidays_from`, copia sus festivos con la misma fecha (RF-19). Si el 29 de
/// febrero no existe en el año nuevo, el festivo que lo incluye en un extremo se acorta, y el de
/// ese único día se omite. También se omite el que, acortado, queda idéntico a otro (RN-06).
pub(super) fn add_year(
    calendar: Calendar,
    year: i16,
    holidays_from: Option<i16>,
) -> Result<Outcome, DomainError> {
    let holidays: Vec<Mark> = holidays_from
        .map(|from| calendar.year(from).map(|from| from.marks().to_vec()))
        .transpose()?
        .unwrap_or_default()
        .into_iter()
        .filter(|mark| mark.kind == MarkKind::Holiday)
        .collect();
    let calendar = calendar.with_year(year)?;
    let none = CopiedHolidays::default();
    let (calendar, holidays) =
        holidays
            .into_iter()
            .try_fold((calendar, none), |(calendar, count), mark| {
                let skipped = CopiedHolidays {
                    skipped: count.skipped + 1,
                    ..count
                };
                let Some(range) = mark.range.in_year(year) else {
                    return Ok((calendar, skipped));
                };
                let shortened = is_shortened(mark.range, range);
                let (calendar, marking) =
                    calendar.with_mark(MarkKind::Holiday, range, mark.description)?;
                let count = match marking {
                    Marking::Added(_) => CopiedHolidays {
                        copied: count.copied + 1,
                        shortened: count.shortened + usize::from(shortened),
                        ..count
                    },
                    Marking::Existing(_) => skipped,
                };
                Ok((calendar, count))
            })?;
    Ok(Outcome::Changed {
        calendar,
        event: Event::YearAdded {
            year,
            quota: DEFAULT_VACATION_QUOTA,
            holidays: holidays_from.map(|from| (from, holidays)),
        },
    })
}

/// Si `moved`, que es `range` en otro año, ha perdido el 29 de febrero de uno de sus extremos.
fn is_shortened(range: DateRange, moved: DateRange) -> bool {
    [(range.from(), moved.from()), (range.to(), moved.to())]
        .into_iter()
        .any(|(before, after)| before.day() != after.day())
}

/// Elimina un año; si tiene `Mark`, solo con `confirmed` (RF-20).
pub(super) fn remove_year(
    calendar: Calendar,
    year: i16,
    confirmed: bool,
) -> Result<Outcome, DomainError> {
    let marks = calendar.year(year)?.marks().len();
    if marks > 0 && !confirmed {
        return Err(DomainError::YearHasMarks { year, marks });
    }
    let (calendar, _) = calendar.without_year(year)?;
    Ok(Outcome::Changed {
        calendar,
        event: Event::YearRemoved { year, marks },
    })
}
