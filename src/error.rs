use axum::{
    Json,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use serde_json::json;

/// What the admin API answers when a request cannot be carried out. The text is shown to the person as is.
#[derive(Debug, thiserror::Error)]
pub enum ApiError {
    #[error("{0}")]
    Invalid(String),
    #[error("Sign in first.")]
    Unauthorized,
    #[error("Wrong password.")]
    WrongPassword,
    /// Someone could not prove who they are.
    #[error("{0}")]
    Denied(String),
    #[error("Too many attempts at once. Try again in a moment.")]
    TooManyAttempts,
    #[error("There is no server named “{0}”.")]
    UnknownServer(String),
    #[error("{0}")]
    Upstream(String),
    #[error("Something went wrong on the server. The log has the details.")]
    Internal(#[from] anyhow::Error),
}

impl ApiError {
    fn status(&self) -> StatusCode {
        match self {
            Self::Invalid(_) => StatusCode::UNPROCESSABLE_ENTITY,
            Self::Unauthorized | Self::WrongPassword | Self::Denied(_) => StatusCode::UNAUTHORIZED,
            Self::TooManyAttempts => StatusCode::TOO_MANY_REQUESTS,
            Self::UnknownServer(_) => StatusCode::NOT_FOUND,
            Self::Upstream(_) => StatusCode::BAD_GATEWAY,
            Self::Internal(_) => StatusCode::INTERNAL_SERVER_ERROR,
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        if let Self::Internal(error) = &self {
            tracing::error!("{error:#}");
        }
        (self.status(), Json(json!({ "error": self.to_string() }))).into_response()
    }
}
