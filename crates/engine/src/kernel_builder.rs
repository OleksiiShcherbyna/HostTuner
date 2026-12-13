//! Extension point only. Building or installing a kernel is out of scope for v1.
pub trait KernelBuilder {
    fn build(&self, request: &KernelBuildRequest) -> anyhow::Result<KernelBuildResult>;
}

#[derive(Debug, Clone)]
pub struct KernelBuildRequest {
    pub configuration: String,
}
#[derive(Debug, Clone)]
pub struct KernelBuildResult {
    pub artifact_path: String,
}

pub struct UnsupportedKernelBuilder;
impl KernelBuilder for UnsupportedKernelBuilder {
    fn build(&self, _request: &KernelBuildRequest) -> anyhow::Result<KernelBuildResult> {
        anyhow::bail!("Kernel rebuilds are not supported in Tunewright v1")
    }
}
