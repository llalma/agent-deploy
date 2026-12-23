# Changelog

All notable changes to this project are documented here.
The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project follows [Semantic Versioning](https://semver.org/).

## [Unreleased]

### Changed
- **Breaking:** runtime IAM policies and attachments are renamed. Destroy and redeploy existing agents.
- **Breaking:** `llm_config` is now `models` (the old key still works), and every entry requires a unique `name`.
- **Breaking:** inference profiles are named `<agent>-<name>`, so existing profiles are replaced on the next apply.

### Added
- AWS tags are applied through the provider's `default_tags`, and to the ECR repository after a push.
- The runtime role gets CloudWatch Logs permissions. `observability` in `agent.yaml` controls logs (on by default), X-Ray tracing and metrics (off by default).
- Custom runtime permissions through `permissions` in `agent.yaml`.
- S3 state locking. Requires OpenTofu or Terraform 1.10 or later.
- Each model's inference profile ARN is passed to the agent as `MODEL_<NAME>`.

### Fixed
- The runtime role can invoke the system inference profiles and foundation models behind each application profile.
- `init` now generates an `agent.yaml` in the current format, and an agent that calls `MODEL_PRIMARY`.

## [0.2.0]
- Added mcp server support

## [0.1.0]

### Added
- Initial release: `validate`, `build`, `push`, `plan`, `apply`, `deploy`, `destroy` and `init` commands.
- AWS (Bedrock AgentCore) and local platforms.
- Azure (Foundry) support, marked experimental.
