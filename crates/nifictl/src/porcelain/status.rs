use crate::error::CliError;
use crate::output::CliOutput;
use nifi_rust_client::dynamic::DynamicClient;

pub async fn status(client: &DynamicClient) -> Result<CliOutput, CliError> {
    CliOutput::from_entity(&client.flow().get_about_info().await?)
}
