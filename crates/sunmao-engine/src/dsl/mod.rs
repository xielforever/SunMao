//! 流水线轻量 DSL
//!
//! 设计原则：
//! 1. **保留现有 `substitute_env` 行为不变**：原 `${VAR}` 字符串替换仅作用于普通
//!    步骤的字符串字段，未定义变量原样保留（与历史上百个 pipeline YAML 兼容）。
//! 2. **DSL 新能力隔离在新增构件**：`expr`（增强条件 / 表达式）、`render`（模板渲染）、
//!    `expand`（for_each 展开）、`engine`（白名单 minijinja 环境）。
//! 3. **for_each 走执行前展开**为普通步骤，控制流不感知循环。
//! 4. **minijinja 仅在 DSL 构件内**出现，不接管普通步骤的字符串替换。

pub mod engine;
pub mod expand;
pub mod expr;
pub mod render;

pub use expr::{eval_condition, substitute_env, WhenResult};

/// DSL 内置函数库 / 过滤器调用的安全限额
pub const MAX_RENDER_BYTES: usize = 1 * 1024 * 1024; // 1 MiB 渲染输出上限
pub const MAX_TEMPLATE_BYTES: usize = 256 * 1024; // 256 KiB 模板源上限
pub const MAX_ITEMS_PER_LOOP: usize = 100; // for_each 展开上限
pub const MAX_LOOP_DEPTH: usize = 5; // for_each 嵌套深度上限