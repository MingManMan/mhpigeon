//! P2-5：JSON 提取统一包装——axum Json 的 rejection（422 {"detail"}）旁路
//! {"error":code} 契约；同名类型遮蔽使 import 处一行切换、handler 体零改动。
//! 反序列化失败一律 ApiError::BadRequest（400）；IntoResponse 与 axum Json 逐字节一致。
use axum::body::Bytes;
use axum::extract::{FromRequest, Request};
use axum::http::header::CONTENT_TYPE;
use axum::response::{IntoResponse, Response};
use serde::de::DeserializeOwned;
use serde::Serialize;

use crate::error::ApiError;

pub struct Json<T>(pub T);

impl<T, S> FromRequest<S> for Json<T>
where
    T: DeserializeOwned,
    S: Send + Sync,
{
    type Rejection = ApiError;

    async fn from_request(req: Request, state: &S) -> Result<Self, Self::Rejection> {
        // Bytes 提取器承 DefaultBodyLimit（2MB）；超限/读失败与语法错同折 400——
        // 旧面 413/422/400 混杂，收编后错误响应单一形态（见 DECISIONS）。
        let bytes = Bytes::from_request(req, state).await.map_err(|_| ApiError::BadRequest)?;
        serde_json::from_slice(&bytes).map(Self).map_err(|_| ApiError::BadRequest)
    }
}

impl<T: Serialize> IntoResponse for Json<T> {
    fn into_response(self) -> Response {
        // T: Serialize 编译期保证可序列化，to_vec 失败在此不可达（同 axum Json 的 infallible 处理）。
        let body = serde_json::to_vec(&self.0).expect("infallible: T: Serialize");
        ([(CONTENT_TYPE, "application/json")], body).into_response()
    }
}
