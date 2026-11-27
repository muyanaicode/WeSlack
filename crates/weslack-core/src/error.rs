use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SelfHealingPayload {
    pub error_code: String,
    pub message: String,
    pub hint: String,
}

#[derive(Debug, Error)]
pub enum WeSlackError {
    #[error("[ERR_SESSION_NOT_WHITELISTED] 会话 `{0}` 未加入监听白名单")]
    SessionNotWhitelisted(String),

    #[error("[ERR_UIPI_PRIVILEGE_MISMATCH] 目标聊天窗口以管理员权限运行，普通权限侧边栏无法接收窗口跟随事件")]
    UipiPrivilegeMismatch,

    #[error("[ERR_EMBEDDING_DIM_MISMATCH] 向量维度不匹配：索引库锁定为 {expected} 维，当前输入为 {actual} 维")]
    EmbeddingDimMismatch { expected: usize, actual: usize },

    #[error("[ERR_LLM_ENDPOINT_UNREACHABLE] 自定义模型服务调用失败：{0}")]
    LlmEndpointUnreachable(String),

    #[error("[ERR_WEBHOOK_DELIVERY_FAILED] 外部连接器推送失败：{0}")]
    WebhookDeliveryFailed(String),

    #[error("[ERR_MCP_SOURCE_OFFLINE] 外部只读 MCP 数据源不可用：{0}")]
    McpSourceOffline(String),

    #[error("[ERR_VAULT_UNAVAILABLE] 本机 wechat-vault 数据底座暂不可用：{0}")]
    VaultUnavailable(String),

    #[error("[ERR_STORAGE_IO] 本地存储或权限校验异常：{0}")]
    StorageIo(String),

    #[error("[ERR_INVALID_INPUT] 输入参数校验未通过：{0}")]
    InvalidInput(String),
}

impl WeSlackError {
    pub fn to_self_healing(&self) -> SelfHealingPayload {
        match self {
            Self::SessionNotWhitelisted(session_id) => SelfHealingPayload {
                error_code: "ERR_SESSION_NOT_WHITELISTED".to_string(),
                message: format!("当前会话（{}）尚未授权只读监听。", session_id),
                hint: "请打开「设置 → 群聊白名单」，勾选该工作群并保存后再刷新聚类。".to_string(),
            },
            Self::UipiPrivilegeMismatch => SelfHealingPayload {
                error_code: "ERR_UIPI_PRIVILEGE_MISMATCH".to_string(),
                message: "检测到聊天客户端运行在更高管理员权限下，系统拦截了窗口位置回调。".to_string(),
                hint: "请以标准用户身份重新启动聊天客户端，或在顶栏切换为「独立置顶窗口 + 视觉 OCR」模式。".to_string(),
            },
            Self::EmbeddingDimMismatch { expected, actual } => SelfHealingPayload {
                error_code: "ERR_EMBEDDING_DIM_MISMATCH".to_string(),
                message: format!(
                    "本地检索库已绑定 {} 维向量，当前请求提供了 {} 维向量。",
                    expected, actual
                ),
                hint: "请前往「设置 → 本地检索库」点击「按新维度重建向量索引」，或恢复原嵌入维度配置。".to_string(),
            },
            Self::LlmEndpointUnreachable(detail) => SelfHealingPayload {
                error_code: "ERR_LLM_ENDPOINT_UNREACHABLE".to_string(),
                message: format!("自定义模型端点响应异常（{}），已自动切换端侧规则引擎兜底。", detail),
                hint: "请打开「设置 → 模型配置」检查 API 地址、模型名称与环境变量密钥后重试。".to_string(),
            },
            Self::WebhookDeliveryFailed(detail) => SelfHealingPayload {
                error_code: "ERR_WEBHOOK_DELIVERY_FAILED".to_string(),
                message: format!("飞书多维表格或 Notion 连接器未确认落库（{}）。", detail),
                hint: "请打开「设置 → 外部连接器」核对 Webhook URL 与字段模板，点击「发送测试卡片」验证返回 HTTP 200。".to_string(),
            },
            Self::McpSourceOffline(detail) => SelfHealingPayload {
                error_code: "ERR_MCP_SOURCE_OFFLINE".to_string(),
                message: format!("外部只读 MCP 数据源未就绪（{}）。", detail),
                hint: "请核对外部 MCP 命令路径是否可执行，或切回默认本机 wechat-vault / 视觉 OCR 模式。".to_string(),
            },
            Self::VaultUnavailable(detail) => SelfHealingPayload {
                error_code: "ERR_VAULT_UNAVAILABLE".to_string(),
                message: format!("本机 wechat-vault 只读查询未就绪（{}）。", detail),
                hint: "请确认 ~/.local/bin/wechat-vault 可执行且已完成初始化解密，或在设置中切换为「屏幕视觉 OCR 零侵入模式」。".to_string(),
            },
            Self::StorageIo(detail) => SelfHealingPayload {
                error_code: "ERR_STORAGE_IO".to_string(),
                message: format!("本地受限数据目录读写异常（{}）。", detail),
                hint: "请确认本机应用数据目录具备当前用户读写权限（macOS 标准权限为目录 0700、配置 0600）。".to_string(),
            },
            Self::InvalidInput(detail) => SelfHealingPayload {
                error_code: "ERR_INVALID_INPUT".to_string(),
                message: detail.clone(),
                hint: "请按表单提示修正输入格式后重新提交。".to_string(),
            },
        }
    }
}

impl From<rusqlite::Error> for WeSlackError {
    fn from(err: rusqlite::Error) -> Self {
        Self::StorageIo(err.to_string())
    }
}

impl From<std::io::Error> for WeSlackError {
    fn from(err: std::io::Error) -> Self {
        Self::StorageIo(err.to_string())
    }
}

pub type Result<T> = std::result::Result<T, WeSlackError>;
