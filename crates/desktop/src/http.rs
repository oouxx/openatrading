//! 跨 native / wasm 的 HTTP 客户端。

use serde_json::Value;

/// 把路径片段编码为 URL 安全形式。
pub fn encode_segment(value: &str) -> String {
    url::form_urlencoded::byte_serialize(value.as_bytes()).collect()
}

/// 把查询参数拼成 `k=v&...`。
pub fn query(pairs: &[(&str, String)]) -> String {
    pairs
        .iter()
        .map(|(key, value)| format!("{key}={}", encode_segment(value)))
        .collect::<Vec<_>>()
        .join("&")
}

pub(super) fn parse_response(status: u16, text: &str) -> Result<Value, String> {
    let success = (200..300).contains(&status);
    let trimmed = text.trim();
    if success {
        if trimmed.is_empty() {
            return Ok(Value::Null);
        }
        return serde_json::from_str(trimmed).map_err(|e| format!("响应解析失败: {e}"));
    }
    if let Ok(value) = serde_json::from_str::<Value>(trimmed) {
        if let Some(message) = value.get("error").and_then(Value::as_str) {
            return Err(message.to_string());
        }
    }
    if trimmed.is_empty() {
        Err(format!("请求失败 (HTTP {status})"))
    } else {
        Err(format!("请求失败 (HTTP {status}): {trimmed}"))
    }
}

#[cfg(not(target_family = "wasm"))]
#[derive(Clone)]
pub(super) struct Http {
    base_url: String,
    client: reqwest::Client,
}

#[cfg(not(target_family = "wasm"))]
impl Http {
    pub fn new(base_url: String) -> Self {
        Self {
            base_url: base_url.trim_end_matches('/').to_string(),
            client: reqwest::Client::new(),
        }
    }

    fn url(&self, path: &str) -> String {
        format!("{}{}", self.base_url, path)
    }

    fn method(method: &str) -> Result<reqwest::Method, String> {
        reqwest::Method::from_bytes(method.as_bytes()).map_err(|e| e.to_string())
    }

    async fn request(
        &self,
        method: &str,
        path: &str,
        body: Option<Value>,
    ) -> Result<Value, String> {
        let mut req = self.client.request(Self::method(method)?, self.url(path));
        if let Some(body) = body {
            req = req.json(&body);
        }
        let resp = req.send().await.map_err(|e| format!("请求失败: {e}"))?;
        let status = resp.status().as_u16();
        let text = resp
            .text()
            .await
            .map_err(|e| format!("响应读取失败: {e}"))?;
        parse_response(status, &text)
    }

    pub async fn get_json(&self, path: &str) -> Result<Value, String> {
        self.request("GET", path, None).await
    }

    pub async fn send_json(
        &self,
        method: &str,
        path: &str,
        body: Option<Value>,
    ) -> Result<Value, String> {
        self.request(method, path, body).await
    }

    pub async fn stream_sse(
        &self,
        path: &str,
        tx: tokio::sync::mpsc::UnboundedSender<Result<String, String>>,
    ) {
        use futures::StreamExt as _;

        let resp = match self.client.get(self.url(path)).send().await {
            Ok(resp) => resp,
            Err(e) => {
                let _ = tx.send(Err(format!("行情流连接失败: {e}")));
                return;
            }
        };
        if !resp.status().is_success() {
            let status = resp.status().as_u16();
            let text = resp.text().await.unwrap_or_default();
            let message = parse_response(status, &text)
                .err()
                .unwrap_or_else(|| format!("行情流请求失败 (HTTP {status})"));
            let _ = tx.send(Err(message));
            return;
        }
        let mut stream = resp.bytes_stream();
        let mut buffer = String::new();
        while let Some(chunk) = stream.next().await {
            let bytes = match chunk {
                Ok(bytes) => bytes,
                Err(e) => {
                    let _ = tx.send(Err(format!("行情流读取失败: {e}")));
                    return;
                }
            };
            buffer.push_str(&String::from_utf8_lossy(&bytes));
            while let Some(index) = buffer.find("\n\n") {
                let block: String = buffer.drain(..index + 2).collect();
                let payload = sse_payload(&block);
                if let Some(payload) = payload {
                    if tx.send(Ok(payload)).is_err() {
                        return;
                    }
                }
            }
        }
        let _ = tx.send(Err("行情流连接已断开".into()));
    }

    pub fn ws_url(&self, path: &str) -> String {
        let base = self
            .base_url
            .replacen("http://", "ws://", 1)
            .replacen("https://", "wss://", 1);
        format!("{base}{path}")
    }
}

/// 从 SSE 事件块中取出 data 行并拼接。
#[cfg(not(target_family = "wasm"))]
pub(super) fn sse_payload(block: &str) -> Option<String> {
    let lines: Vec<&str> = block
        .lines()
        .filter_map(|line| line.strip_prefix("data:"))
        .map(|line| line.strip_prefix(' ').unwrap_or(line))
        .collect();
    if lines.is_empty() {
        None
    } else {
        Some(lines.join("\n"))
    }
}

#[cfg(target_family = "wasm")]
#[derive(Clone)]
pub(super) struct Http {
    base_url: String,
}

#[cfg(target_family = "wasm")]
impl Http {
    pub fn new(base_url: String) -> Self {
        Self {
            base_url: base_url.trim_end_matches('/').to_string(),
        }
    }

    pub fn url(&self, path: &str) -> String {
        if self.base_url.is_empty() {
            path.to_string()
        } else {
            format!("{}{}", self.base_url, path)
        }
    }

    pub fn ws_url(&self, path: &str) -> String {
        if !self.base_url.is_empty() {
            let base = self
                .base_url
                .replacen("http://", "ws://", 1)
                .replacen("https://", "wss://", 1);
            return format!("{base}{path}");
        }
        if let Some(window) = web_sys::window() {
            let location = window.location();
            let protocol = location.protocol().unwrap_or_default();
            let host = location.host().unwrap_or_default();
            let scheme = if protocol == "https:" { "wss" } else { "ws" };
            format!("{scheme}://{host}{path}")
        } else {
            path.to_string()
        }
    }

    async fn request(
        &self,
        method: &'static str,
        path: &str,
        body: Option<Value>,
    ) -> Result<Value, String> {
        let url = self.url(path);
        let (tx, rx) = futures::channel::oneshot::channel();
        wasm_bindgen_futures::spawn_local(async move {
            let result = wasm_request(&url, method, body).await;
            let _ = tx.send(result);
        });
        rx.await.map_err(|_| "请求已取消".to_string())?
    }

    pub async fn get_json(&self, path: &str) -> Result<Value, String> {
        self.request("GET", path, None).await
    }

    pub async fn send_json(
        &self,
        method: &'static str,
        path: &str,
        body: Option<Value>,
    ) -> Result<Value, String> {
        self.request(method, path, body).await
    }
}

#[cfg(target_family = "wasm")]
async fn wasm_request(url: &str, method: &str, body: Option<Value>) -> Result<Value, String> {
    use wasm_bindgen::JsCast as _;
    use wasm_bindgen_futures::JsFuture;

    let window = web_sys::window().ok_or_else(|| "浏览器 window 不存在".to_string())?;
    let opts = web_sys::RequestInit::new();
    opts.set_method(method);
    opts.set_mode(web_sys::RequestMode::SameOrigin);
    let headers = web_sys::Headers::new().map_err(|e| format!("{e:?}"))?;
    if let Some(body) = body {
        headers
            .set("Content-Type", "application/json")
            .map_err(|e| format!("{e:?}"))?;
        opts.set_body(&wasm_bindgen::JsValue::from_str(&body.to_string()));
    }
    opts.set_headers(&headers);
    let request = web_sys::Request::new_with_str_and_init(url, &opts)
        .map_err(|e| format!("构造请求失败: {e:?}"))?;
    let resp_value = JsFuture::from(window.fetch_with_request(&request))
        .await
        .map_err(|e| format!("请求失败: {e:?}"))?;
    let resp: web_sys::Response = resp_value
        .dyn_into()
        .map_err(|_| "响应类型异常".to_string())?;
    let status = resp.status();
    let text = JsFuture::from(resp.text().map_err(|e| format!("{e:?}"))?)
        .await
        .map_err(|e| format!("响应读取失败: {e:?}"))?
        .as_string()
        .unwrap_or_default();
    parse_response(status, &text)
}

/// 浏览器文件选择：返回 `(文件名, 字节)` 列表。
#[cfg(target_family = "wasm")]
pub fn pick_files_web(
) -> impl std::future::Future<Output = Result<Vec<(String, Vec<u8>)>, String>> + Send + 'static {
    let (tx, rx) = futures::channel::oneshot::channel();
    wasm_bindgen_futures::spawn_local(async move {
        let _ = tx.send(pick_files_impl().await);
    });
    async move { rx.await.unwrap_or_else(|_| Err("选择文件已取消".into())) }
}

#[cfg(target_family = "wasm")]
async fn pick_files_impl() -> Result<Vec<(String, Vec<u8>)>, String> {
    use std::cell::RefCell;
    use std::rc::Rc;
    use wasm_bindgen::closure::Closure;
    use wasm_bindgen::JsCast as _;
    use wasm_bindgen_futures::JsFuture;

    let window = web_sys::window().ok_or_else(|| "浏览器 window 不存在".to_string())?;
    let document = window
        .document()
        .ok_or_else(|| "浏览器 document 不存在".to_string())?;
    let element = document
        .create_element("input")
        .map_err(|e| format!("创建文件选择器失败: {e:?}"))?;
    let input: web_sys::HtmlInputElement = element
        .dyn_into()
        .map_err(|_| "文件选择器类型异常".to_string())?;
    input.set_type("file");
    input.set_multiple(true);

    let (done_tx, done_rx) = futures::channel::oneshot::channel::<()>();
    let done_tx = Rc::new(RefCell::new(Some(done_tx)));
    let change_tx = Rc::clone(&done_tx);
    let change = Closure::<dyn FnMut(web_sys::Event)>::new(move |_: web_sys::Event| {
        if let Some(tx) = change_tx.borrow_mut().take() {
            let _ = tx.send(());
        }
    });
    input
        .add_event_listener_with_callback("change", change.as_ref().unchecked_ref())
        .map_err(|e| format!("监听文件选择失败: {e:?}"))?;
    let cancel_tx = Rc::clone(&done_tx);
    let cancel = Closure::<dyn FnMut(web_sys::Event)>::new(move |_: web_sys::Event| {
        if let Some(tx) = cancel_tx.borrow_mut().take() {
            let _ = tx.send(());
        }
    });
    input
        .add_event_listener_with_callback("cancel", cancel.as_ref().unchecked_ref())
        .map_err(|e| format!("监听文件取消失败: {e:?}"))?;
    input.click();
    let _ = done_rx.await;

    let file_list = input.files().ok_or_else(|| "未选择文件".to_string())?;
    let mut files = Vec::new();
    for index in 0..file_list.length() {
        let Some(file) = file_list.get(index) else {
            continue;
        };
        let file: web_sys::File = file.dyn_into().map_err(|_| "文件类型异常".to_string())?;
        let name = file.name();
        let buffer = JsFuture::from(file.array_buffer())
            .await
            .map_err(|e| format!("读取文件失败: {e:?}"))?;
        let bytes = js_sys::Uint8Array::new(&buffer).to_vec();
        files.push((name, bytes));
    }
    drop(change);
    drop(cancel);
    Ok(files)
}
