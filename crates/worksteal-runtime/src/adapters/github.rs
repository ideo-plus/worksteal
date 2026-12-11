//! GitHub（GraphQL・Webhook）の実アダプタ。段 3d-1 がこのモジュールの中だけを実装する。

mod gh_graphql_adapter;
mod github_timestamp;
mod graphql_query_text;
mod graphql_snapshot;
mod label_policy;
mod pagination_ledger;
mod rate_limit_window;

pub use gh_graphql_adapter::GitHubGraphQlAdapter;
pub use github_timestamp::parse_github_timestamp;
pub use graphql_query_text::{Q_ISSUES, Q_MORE, Q_PRS, TASK_QUERY_MAX_ISSUES, task_query};
pub use label_policy::LabelPolicy;
pub use pagination_ledger::PaginationLedger;
pub use rate_limit_window::RateLimitWindow;
