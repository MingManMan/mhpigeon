use axum::response::IntoResponse;

#[derive(Debug)]
pub enum ApiError {
    GroupNotFound,
    MemberNotFound,
    MessageNotFound,
    MemberSecretInvalid,
    InviteInvalid,
    NameTaken,
    KindInvalid,
    LeaseHeld,
    SlotTaken,
    /// 越权操作（INV06：资源释放唯一入口=登记人本人，他人 403）。
    Forbidden,
    /// 资源不存在/gid 不符/已释放（INV06，统一 404 不分泄漏细分）。
    ResourceNotFound,
    RateLimited,
    MessageTooLarge,
    BadRequest,
    /// GET /v1/audit：settings 未配置 admin_token，审计面未就绪。
    AdminNotConfigured,
    /// GET /v1/audit：Bearer token 缺失/比对不符。
    AdminUnauthorized,
    Db(String),
}

impl ApiError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::GroupNotFound => "group_not_found",
            Self::MemberNotFound => "member_not_found",
            Self::MessageNotFound => "message_not_found",
            Self::MemberSecretInvalid => "member_secret_invalid",
            Self::InviteInvalid => "invite_invalid",
            Self::NameTaken => "name_taken",
            Self::KindInvalid => "kind_invalid",
            Self::LeaseHeld => "lease_held",
            Self::SlotTaken => "slot_taken",
            Self::Forbidden => "forbidden",
            Self::ResourceNotFound => "resource_not_found",
            Self::RateLimited => "rate_limited",
            Self::MessageTooLarge => "message_too_large",
            Self::BadRequest => "bad_request",
            Self::AdminNotConfigured => "admin_not_configured",
            Self::AdminUnauthorized => "admin_unauthorized",
            Self::Db(_) => "db_error",
        }
    }
    pub fn status(&self) -> u16 {
        match self {
            Self::MemberSecretInvalid | Self::InviteInvalid => 401,
            Self::AdminUnauthorized => 401,
            Self::AdminNotConfigured => 503,
            Self::GroupNotFound | Self::MemberNotFound | Self::MessageNotFound
            | Self::ResourceNotFound => 404,
            Self::Forbidden => 403,
            Self::NameTaken | Self::LeaseHeld | Self::SlotTaken => 409,
            Self::RateLimited => 429,
            Self::MessageTooLarge | Self::KindInvalid | Self::BadRequest => 400,
            Self::Db(_) => 500,
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> axum::response::Response {
        let st = self.status();
        (
            axum::http::StatusCode::from_u16(st).unwrap(),
            axum::Json(serde_json::json!({"error": self.code()})),
        ).into_response()
    }
}

impl From<rusqlite::Error> for ApiError {
    fn from(e: rusqlite::Error) -> Self { Self::Db(e.to_string()) }
}

pub type ApiResult<T> = Result<T, ApiError>;

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn codes_are_stable_strings() {
        assert_eq!(ApiError::GroupNotFound.code(), "group_not_found");
        assert_eq!(ApiError::MemberNotFound.code(), "member_not_found");
        assert_eq!(ApiError::MessageNotFound.code(), "message_not_found");
        assert_eq!(ApiError::MemberSecretInvalid.code(), "member_secret_invalid");
        assert_eq!(ApiError::InviteInvalid.code(), "invite_invalid");
        assert_eq!(ApiError::NameTaken.code(), "name_taken");
        assert_eq!(ApiError::KindInvalid.code(), "kind_invalid");
        assert_eq!(ApiError::LeaseHeld.code(), "lease_held");
        assert_eq!(ApiError::SlotTaken.code(), "slot_taken");
        assert_eq!(ApiError::RateLimited.code(), "rate_limited");
        assert_eq!(ApiError::MessageTooLarge.code(), "message_too_large");
        assert_eq!(ApiError::Db("x".into()).code(), "db_error");
        assert_eq!(ApiError::AdminNotConfigured.code(), "admin_not_configured");
        assert_eq!(ApiError::AdminUnauthorized.code(), "admin_unauthorized");
        assert_eq!(ApiError::Forbidden.code(), "forbidden");
        assert_eq!(ApiError::ResourceNotFound.code(), "resource_not_found");
    }
    #[test]
    fn status_mapping() {
        assert_eq!(ApiError::MessageTooLarge.status(), 400);
        assert_eq!(ApiError::BadRequest.code(), "bad_request");
        assert_eq!(ApiError::BadRequest.status(), 400);
        assert_eq!(ApiError::MemberSecretInvalid.status(), 401);
        assert_eq!(ApiError::InviteInvalid.status(), 401);
        assert_eq!(ApiError::GroupNotFound.status(), 404);
        assert_eq!(ApiError::MemberNotFound.status(), 404);
        assert_eq!(ApiError::MessageNotFound.status(), 404);
        assert_eq!(ApiError::NameTaken.status(), 409);
        assert_eq!(ApiError::LeaseHeld.status(), 409);
        assert_eq!(ApiError::SlotTaken.status(), 409);
        assert_eq!(ApiError::RateLimited.status(), 429);
        assert_eq!(ApiError::KindInvalid.status(), 400);
        assert_eq!(ApiError::Db("x".into()).status(), 500);
        assert_eq!(ApiError::AdminNotConfigured.status(), 503);
        assert_eq!(ApiError::AdminUnauthorized.status(), 401);
        assert_eq!(ApiError::Forbidden.status(), 403);
        assert_eq!(ApiError::ResourceNotFound.status(), 404);
    }
}
