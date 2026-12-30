# Integration test coverage

<!-- markdownlint-disable MD033 -->

This file lists what each NiFi version added and whether a generated integration
test covers it. The tables are written by `cargo run -p nifi-openapi-gen`, so do
not edit them by hand. Run the tests with `./tests/run.sh`.

A check mark means that at least one test exists. For many endpoints that is only
a check that older NiFi versions reject the call. Calls that need special test data,
such as the `/connectors` endpoints, are not made against a version that supports them.

<!-- INTEGRATION_COVERAGE_START -->
**8** NiFi versions compared · **80** added endpoints (80 tested) · **1** added enum values (1 tested) · **32** added fields (3 tested) · **2** added query parameters (2 tested)

<details><summary>2.7.2 (vs 2.6.0)</summary>

| Category | What | Has a test |
|----------|------|------------|
| Added endpoint | `POST /controller-services/{id}/bulletins/clear-requests` | ✓ |
| Added endpoint | `POST /controller/flow-analysis-rules/{id}/bulletins/clear-requests` | ✓ |
| Added endpoint | `POST /controller/parameter-providers/{id}/bulletins/clear-requests` | ✓ |
| Added endpoint | `POST /controller/registry-clients/{id}/bulletins/clear-requests` | ✓ |
| Added endpoint | `POST /controller/registry-clients/{id}/config/analysis` | ✓ |
| Added endpoint | `POST /controller/registry-clients/{id}/config/verification-requests` | ✓ |
| Added endpoint | `DELETE /controller/registry-clients/{id}/config/verification-requests/{requestId}` | ✓ |
| Added endpoint | `GET /controller/registry-clients/{id}/config/verification-requests/{requestId}` | ✓ |
| Added endpoint | `GET /flow/flow-registry-client-definition/{group}/{artifact}/{version}/{type}` | ✓ |
| Added endpoint | `GET /flow/listen-ports` | ✓ |
| Added endpoint | `POST /flow/process-groups/{id}/bulletins/clear-requests` | ✓ |
| Added endpoint | `POST /input-ports/{id}/bulletins/clear-requests` | ✓ |
| Added endpoint | `POST /output-ports/{id}/bulletins/clear-requests` | ✓ |
| Added endpoint | `POST /parameter-providers/{id}/bulletins/clear-requests` | ✓ |
| Added endpoint | `POST /processors/{id}/bulletins/clear-requests` | ✓ |
| Added endpoint | `POST /remote-process-groups/{id}/bulletins/clear-requests` | ✓ |
| Added endpoint | `POST /reporting-tasks/{id}/bulletins/clear-requests` | ✓ |
| Query param | `GET /flow/metrics/{producer}` +`flowMetricsReportingStrategy` | ✓ |
| Field presence | `BulletinDto.stack_trace` |  |
| Field presence | `BulletinDto.timestamp_iso` |  |
| Field presence | `BulletinEntity.timestamp_iso` |  |
| Field presence | `ComponentManifest.flow_registry_clients` |  |
| Field presence | `ProcessorDto.physical_state` |  |
| Field presence | `ProcessorEntity.physical_state` | ✓ |
| Field presence | `PropertyDescriptor.listen_port_definition` |  |
| Field presence | `VersionedPropertyDescriptor.listen_port_definition` |  |

</details>

<details><summary>2.8.0 (vs 2.7.2)</summary>

| Category | What | Has a test |
|----------|------|------------|
| Enum value | `IncludedRegistries::VersionInfo` accepted | ✓ |
| Field presence | `ProvenanceEventDto.event_timestamp` | ✓ |
| Field presence | `ProvenanceNodeDto.component_type` |  |

</details>

<details><summary>2.9.0 (vs 2.8.0)</summary>

| Category | What | Has a test |
|----------|------|------------|
| Added endpoint | `POST /connectors` | ✓ |
| Added endpoint | `GET /connectors/{connectorId}/flow/process-groups/{processGroupId}` | ✓ |
| Added endpoint | `GET /connectors/{connectorId}/flow/process-groups/{processGroupId}/controller-services` | ✓ |
| Added endpoint | `DELETE /connectors/{id}` | ✓ |
| Added endpoint | `GET /connectors/{id}` | ✓ |
| Added endpoint | `PUT /connectors/{id}` | ✓ |
| Added endpoint | `POST /connectors/{id}/apply-update` | ✓ |
| Added endpoint | `GET /connectors/{id}/assets` | ✓ |
| Added endpoint | `POST /connectors/{id}/assets` | ✓ |
| Added endpoint | `GET /connectors/{id}/assets/{assetId}` | ✓ |
| Added endpoint | `GET /connectors/{id}/configuration-steps` | ✓ |
| Added endpoint | `GET /connectors/{id}/configuration-steps/{configurationStepName}` | ✓ |
| Added endpoint | `PUT /connectors/{id}/configuration-steps/{configurationStepName}` | ✓ |
| Added endpoint | `GET /connectors/{id}/configuration-steps/{configurationStepName}/property-groups/{propertyGroupName}/properties/{propertyName}/allowable-values` | ✓ |
| Added endpoint | `POST /connectors/{id}/configuration-steps/{configurationStepName}/verify-config` | ✓ |
| Added endpoint | `DELETE /connectors/{id}/configuration-steps/{configurationStepName}/verify-config/{requestId}` | ✓ |
| Added endpoint | `GET /connectors/{id}/configuration-steps/{configurationStepName}/verify-config/{requestId}` | ✓ |
| Added endpoint | `GET /connectors/{id}/controller-services/{controllerServiceId}/state` | ✓ |
| Added endpoint | `POST /connectors/{id}/controller-services/{controllerServiceId}/state/clear-requests` | ✓ |
| Added endpoint | `DELETE /connectors/{id}/drain` | ✓ |
| Added endpoint | `POST /connectors/{id}/drain` | ✓ |
| Added endpoint | `GET /connectors/{id}/processors/{processorId}/state` | ✓ |
| Added endpoint | `POST /connectors/{id}/processors/{processorId}/state/clear-requests` | ✓ |
| Added endpoint | `POST /connectors/{id}/purge-requests` | ✓ |
| Added endpoint | `DELETE /connectors/{id}/purge-requests/{purge-request-id}` | ✓ |
| Added endpoint | `GET /connectors/{id}/purge-requests/{purge-request-id}` | ✓ |
| Added endpoint | `PUT /connectors/{id}/run-status` | ✓ |
| Added endpoint | `GET /connectors/{id}/search-results` | ✓ |
| Added endpoint | `GET /connectors/{id}/secrets` | ✓ |
| Added endpoint | `GET /connectors/{id}/status` | ✓ |
| Added endpoint | `DELETE /connectors/{id}/working-configuration` | ✓ |
| Added endpoint | `GET /flow/connector-definition/{group}/{artifact}/{version}/{type}` | ✓ |
| Added endpoint | `GET /flow/connector-types` | ✓ |
| Added endpoint | `GET /flow/connectors` | ✓ |
| Added endpoint | `GET /flow/steps/{group}/{artifact}/{version}/{connectorType}/{stepName}` | ✓ |
| Field presence | `AssetReferenceDto.missing_content` |  |
| Field presence | `ComponentManifest.connectors` |  |
| Field presence | `ConfigVerificationResultDto.subject` |  |
| Field presence | `CurrentUserEntity.connectors_permissions` |  |
| Field presence | `DifferenceDto.environmental` |  |
| Field presence | `NarDetailsEntity.connector_types` |  |
| Field presence | `ProvenanceEventDto.connector_id` | ✓ |
| Field presence | `VersionedControllerService.component_state` |  |
| Field presence | `VersionedProcessor.component_state` |  |
| Field presence | `VersionedReportingTask.component_state` |  |

</details>

<details><summary>2.10.0 (vs 2.9.0)</summary>

| Category | What | Has a test |
|----------|------|------------|
| Added endpoint | `GET /connectors/{connectorId}/flow/process-groups/{processGroupId}/parameter-context` | ✓ |
| Added endpoint | `DELETE /connectors/{id}/troubleshooting` | ✓ |
| Added endpoint | `POST /connectors/{id}/troubleshooting` | ✓ |
| Added endpoint | `POST /versions/process-groups/{id}/branches` | ✓ |
| Query param | `GET /process-groups/{id}/download` +`includeComponentState` | ✓ |

</details>

<details><summary>2.11.0 (vs 2.10.0)</summary>

| Category | What | Has a test |
|----------|------|------------|
| Added endpoint | `POST /connectors/{id}/backlog-requests` | ✓ |
| Added endpoint | `DELETE /connectors/{id}/backlog-requests/{requestId}` | ✓ |
| Added endpoint | `GET /connectors/{id}/backlog-requests/{requestId}` | ✓ |
| Added endpoint | `GET /connectors/{id}/connections/{connectionId}/status/history` | ✓ |
| Added endpoint | `POST /connectors/{id}/migration-payloads` | ✓ |
| Added endpoint | `POST /connectors/{id}/migration-requests` | ✓ |
| Added endpoint | `DELETE /connectors/{id}/migration-requests/{requestId}` | ✓ |
| Added endpoint | `GET /connectors/{id}/migration-requests/{requestId}` | ✓ |
| Added endpoint | `GET /connectors/{id}/migration-sources` | ✓ |
| Added endpoint | `GET /connectors/{id}/process-groups/{processGroupId}/status/history` | ✓ |
| Added endpoint | `GET /connectors/{id}/processors/{processorId}/status/history` | ✓ |
| Added endpoint | `GET /connectors/{id}/remote-process-groups/{remoteProcessGroupId}/status/history` | ✓ |
| Added endpoint | `POST /processors/{id}/backlog-requests` | ✓ |
| Added endpoint | `DELETE /processors/{id}/backlog-requests/{requestId}` | ✓ |
| Added endpoint | `GET /processors/{id}/backlog-requests/{requestId}` | ✓ |
| Added endpoint | `PUT /versions/process-groups/{id}/rebase` | ✓ |
| Added endpoint | `GET /versions/rebase-analysis/process-groups/{id}` | ✓ |
| Added endpoint | `POST /versions/rebase-requests/process-groups/{id}` | ✓ |
| Added endpoint | `DELETE /versions/rebase-requests/{id}` | ✓ |
| Added endpoint | `GET /versions/rebase-requests/{id}` | ✓ |
| Field presence | `ProcessorDto.supports_backlog_reporting` |  |

</details>

<details><summary>2.12.0 (vs 2.11.0)</summary>

| Category | What | Has a test |
|----------|------|------------|
| Added endpoint | `GET /connectors/{id}/controller-services/{controllerServiceId}` | ✓ |

</details>

<details><summary>2.13.0 (vs 2.12.0)</summary>

| Category | What | Has a test |
|----------|------|------------|
| Added endpoint | `GET /connectors/{id}/process-groups/{processGroupId}` | ✓ |
| Added endpoint | `GET /connectors/{id}/process-groups/{processGroupId}/download` | ✓ |
| Added endpoint | `PUT /flow/process-groups/{id}/sources` | ✓ |
| Field presence | `ConnectorDto.expected_bundle` |  |
| Field presence | `ConnectorDto.flow_evolution_status` |  |
| Field presence | `ConnectorDto.supports_backlog_reporting` |  |
| Field presence | `ConnectorRunStatusEntity.expected_bundle` |  |
| Field presence | `ProcessGroupDto.resolved_execution_engine` |  |
| Field presence | `ProcessGroupDto.stateless_flow_file_content_in_memory_heap_percentage` |  |
| Field presence | `ProcessGroupDto.stateless_flow_file_content_in_memory_max` |  |
| Field presence | `ProcessGroupEntity.resolved_execution_engine` |  |
| Field presence | `ProcessGroupFlowDto.resolved_execution_engine` |  |
| Field presence | `VersionedProcessGroup.stateless_flow_file_content_in_memory_heap_percentage` |  |
| Field presence | `VersionedProcessGroup.stateless_flow_file_content_in_memory_max` |  |

</details>

<!-- INTEGRATION_COVERAGE_END -->
