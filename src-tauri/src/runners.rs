//! Maps persisted job `(kind, params)` to runnable futures. Keeping this mapping in
//! one place is what makes jobs retryable and resumable after a restart.

use crate::error::{AppError, AppResult};
use crate::jobs::{Factory, JobCtx, Runner};
use crate::state::AppState;
use futures_util::future::BoxFuture;
use std::sync::{Arc, Weak};

pub fn factory(state: Weak<AppState>) -> Factory {
    Arc::new(
        move |kind: &str, params: &serde_json::Value| -> AppResult<Runner> {
            let st = state
                .upgrade()
                .ok_or_else(|| AppError::new("internal", "应用正在退出"))?;
            let params = params.clone();
            let kind = kind.to_string();
            Ok(Box::new(
                move |ctx: Arc<JobCtx>| -> BoxFuture<'static, AppResult<()>> {
                    Box::pin(async move {
                        match kind.as_str() {
                            "install_instance" => {
                                let p = serde_json::from_value(params)?;
                                crate::install::install_instance(ctx, st, p).await
                            }
                            "install_java" => {
                                let comp = params["component"]
                                    .as_str()
                                    .unwrap_or("java-runtime-delta")
                                    .to_string();
                                let env = crate::meta::mojang::Env::current();
                                let plan =
                                    crate::java::plan_runtime(&st.client(), &st.paths, &comp, &env)
                                        .await?;
                                ctx.download(plan.files.clone()).await?;
                                crate::java::finish_runtime(&plan)?;
                                st.invalidate_java();
                                Ok(())
                            }
                            "install_content" => {
                                crate::content::install::run_job(ctx, st, params).await
                            }
                            "update_content" => {
                                crate::content::install::run_update_job(ctx, st, params).await
                            }
                            "import_modpack" => {
                                crate::modpack::run_import_job(ctx, st, params).await
                            }
                            other => {
                                Err(AppError::new("internal", format!("未知任务类型：{other}")))
                            }
                        }
                    })
                },
            ))
        },
    )
}
