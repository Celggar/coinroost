//! One employer's payroll as an Excel file, for the summary's download: built from the same computation as
//! `GET /api/v1/payroll`, so the file never disagrees with the card.

use axum::extract::{Path, Query, State};
use axum::http::header::{CONTENT_DISPOSITION, CONTENT_TYPE};
use axum::response::IntoResponse;
use serde::Deserialize;
use time::{Date, OffsetDateTime};
use utoipa::{IntoParams, ToSchema};
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;
use uuid::Uuid;

use crate::AppState;
use crate::auth::Session;
use crate::employers;
use crate::error::{ApiError, ApiResult, Problem};
use crate::payroll_sheet::{self, Lang};
use crate::routes::payroll::view;

const XLSX: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet";

pub fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::new().routes(routes!(export))
}

#[derive(Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct ExportQuery {
    /// The day to measure at (today in UTC when absent): send the person's today, as for the card.
    as_of: Option<Date>,
    /// The language of the sheet's words (Spanish when absent): send the page's.
    #[param(inline)]
    lang: Option<Lang>,
}

/// An Excel workbook, byte for byte.
#[derive(ToSchema)]
#[schema(value_type = String, format = Binary)]
#[expect(dead_code, reason = "it only describes the response body in the contract")]
pub struct Workbook(Vec<u8>);

/// A Latin letter with a mark, as the plain letter: a name keeps its words whole in the file name.
fn plain(c: char) -> Option<char> {
    const MARKED: [(&str, char); 7] = [
        ("àáâãäå", 'a'),
        ("èéêë", 'e'),
        ("ìíîï", 'i'),
        ("òóôõö", 'o'),
        ("ùúûü", 'u'),
        ("ñ", 'n'),
        ("ç", 'c'),
    ];
    MARKED
        .iter()
        .find(|(marked, _)| marked.contains(c))
        .map(|(_, letter)| *letter)
}

/// The file's name: the employer's name in lowercase letters, digits and hyphens, then the day.
fn file_name(employer: &str, as_of: Date) -> String {
    let mut slug = String::new();
    for c in employer.chars().flat_map(char::to_lowercase) {
        if c.is_ascii_alphanumeric() {
            slug.push(c);
        } else if let Some(letter) = plain(c) {
            slug.push(letter);
        } else if !slug.is_empty() && !slug.ends_with('-') {
            slug.push('-');
        }
    }
    let slug = slug.trim_end_matches('-');
    format!("{}-{as_of}.xlsx", if slug.is_empty() { "payroll" } else { slug })
}

/// One employer's fortnights as an Excel workbook: what it owes, then the history. Another household's employer is
/// not found.
#[utoipa::path(get, path = "/api/v1/payroll/{employer_id}/export", tag = "payroll",
    params(("employer_id" = Uuid, Path, description = "The employer"), ExportQuery),
    responses(
        (status = OK, description = "The employer's payroll as an Excel workbook",
            content_type = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet", body = Workbook),
        (status = UNAUTHORIZED, description = "No valid session", body = Problem),
        (status = NOT_FOUND, description = "No such employer in the household", body = Problem)))]
async fn export(
    State(state): State<AppState>,
    session: Session,
    Path(employer_id): Path<Uuid>,
    Query(query): Query<ExportQuery>,
) -> ApiResult<impl IntoResponse> {
    let as_of = query.as_of.unwrap_or_else(|| OffsetDateTime::now_utc().date());
    let owing = employers::owing(&state.db, session.household_id, as_of).await?;
    let found = owing
        .into_iter()
        .find(|o| o.employer.id == employer_id)
        .ok_or(ApiError::NotFound)?;
    let payroll = view(found);
    let bytes = payroll_sheet::workbook(&payroll, as_of, query.lang.unwrap_or_default())
        .map_err(|e| ApiError::Internal(format!("the payroll workbook: {e}")))?;
    let disposition = format!("attachment; filename=\"{}\"", file_name(&payroll.name, as_of));
    Ok((
        [
            (CONTENT_TYPE, XLSX.to_owned()),
            (CONTENT_DISPOSITION, disposition),
        ],
        bytes,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::macros::date;

    #[test]
    fn a_file_name_holds_the_employer_and_the_day_only() {
        assert_eq!(
            file_name("Acme Payroll, S.A.", date!(2026 - 06 - 05)),
            "acme-payroll-s-a-2026-06-05.xlsx"
        );
        assert_eq!(
            file_name("Müller & Søn", date!(2026 - 06 - 05)),
            "muller-s-n-2026-06-05.xlsx"
        );
        assert_eq!(file_name("¿?", date!(2026 - 06 - 05)), "payroll-2026-06-05.xlsx");
        assert_eq!(
            file_name("Café Crème", date!(2026 - 06 - 05)),
            "cafe-creme-2026-06-05.xlsx"
        );
    }
}
