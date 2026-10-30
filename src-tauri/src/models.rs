//! 模型管家（只检测不清理）：盘点本地大模型文件，列出来交给用户自己决定。
//! 只读枚举已知的本地模型存放目录，报告 来源/文件名/大小/完整路径；从不删除任何东西。
//! 设计范式同"安装包残留检测"：帮用户看清，不替用户删。

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelEntry {
    /// 来源应用，如 "LM Studio" / "Ollama" / "HuggingFace"
    pub source: String,
    /// 文件名
    pub name: String,
    /// 完整路径（供"打开所在文件夹"）
    pub path: String,
    pub size: u64,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelScan {
    pub entries: Vec<ModelEntry>,
    pub total_size: u64,
}

/// 至少多大才算"大模型文件"（更小的多是分词器/配置，不值得列）。
const MIN_SIZE: u64 = 50 * 1024 * 1024; // 50MB

fn is_model_file(name_lower: &str) -> bool {
    name_lower.ends_with(".gguf")
        || name_lower.ends_with(".safetensors")
        || name_lower.ends_with(".bin")
        || name_lower.ends_with(".pt")
        || name_lower.ends_with(".pth")
        || name_lower.ends_with(".onnx")
}

/// 递归收集某目录下的大模型文件（jwalk 只读元数据；Ollama 的内容寻址 blob 无扩展名，单独放行）。
fn collect_models(root: &Path, source: &str, out: &mut Vec<ModelEntry>) {
    if !root.exists() {
        return;
    }
    for e in jwalk::WalkDir::new(root).skip_hidden(false).into_iter().flatten() {
        if !e.file_type().is_file() {
            continue;
        }
        let Ok(meta) = e.metadata() else { continue };
        let size = meta.len();
        if size < MIN_SIZE {
            continue;
        }
        let p = e.path();
        let name = p
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        let nl = name.to_lowercase();
        // Ollama 权重为 blobs/sha256-<hash>（无扩展名），按来源放行
        let is_ollama_blob = source == "Ollama" && nl.starts_with("sha256");
        if !is_model_file(&nl) && !is_ollama_blob {
            continue;
        }
        out.push(ModelEntry {
            source: source.to_string(),
            name,
            path: p.to_string_lossy().to_string(),
            size,
        });
    }
}

/// 盘点本地大模型文件。只扫已知模型目录，只读，不删除。
pub fn scan_models() -> ModelScan {
    let profile = std::env::var("USERPROFILE").unwrap_or_default();
    let local = std::env::var("LOCALAPPDATA").unwrap_or_default();
    let base = PathBuf::from(&profile);
    // (来源标签, 目录)。同一来源可能有多个候选路径。
    let candidates: Vec<(&str, PathBuf)> = vec![
        ("LM Studio", base.join(".lmstudio").join("models")),
        ("LM Studio", base.join(".cache").join("lm-studio").join("models")),
        ("Ollama", base.join(".ollama").join("models")),
        ("HuggingFace", base.join(".cache").join("huggingface")),
        ("GPT4All", base.join(".cache").join("gpt4all")),
        ("GPT4All", PathBuf::from(&local).join("nomic.ai").join("GPT4All")),
        ("ModelScope", base.join(".cache").join("modelscope")),
    ];
    let mut out: Vec<ModelEntry> = Vec::new();
    for (source, path) in &candidates {
        collect_models(path, source, &mut out);
    }
    out.sort_by(|a, b| b.size.cmp(&a.size));
    let total_size = out.iter().map(|e| e.size).sum();
    ModelScan { entries: out, total_size }
}
