# Agent Deployment CLI

A unified command-line tool for building and deploying AI agents to multiple platforms.
Suports:
    * AWS (Bedrock AgentCore)
    * Azure (Foundry) (**Experimental**: incomplete, may change or break)
    * local deployment (Preview)

**Currently only support pythons**


## Overview

The Agent Deployment CLI handles the full lifecycle of deploying containerized agents:

1. **Build**: Compile your agent container image using Docker or Podman
2. **Push**: Upload the image to your platform's registry (ECR for AWS, ACR for Azure)
3. **Plan**: Preview infrastructure changes with Terraform/OpenTofu
4. **Apply**: Create or update the agent runtime and supporting infrastructure
5. **Destroy**: Clean up deployed resources

## Installation

Requires (at runtime):
- **Docker** or **Podman** for building images
- **OpenTofu** or **Terraform** for infrastructure
- **AWS CLI** or **Azure CLI** for cloud operations (platform-specific)

### Download a release binary

Pre-built binaries for Linux (x86_64, aarch64), macOS (Intel, Apple Silicon) are available on the [Releases](https://github.com/llalma/agent-deployment-cli/releases) page.

Download and extract, then add to your PATH or run directly:

```bash
tar xzf agent-deployment-cli-v0.1.0-x86_64-unknown-linux-gnu.tar.gz
./agent-deployment-cli-v0.1.0-x86_64-unknown-linux-gnu/agent-deployment-cli --help
```

### Build from source

Build from source:

```bash
cargo build --release
./target/release/agent-deployment-cli --help
```

## Quick Start

### 1. Initialize a new agent project

```bash
agent-deployment-cli init --working-dir ./my-agent
```

This creates the template files for a Python agent. Edit them:
- `agent.yaml`: Agent metadata and configuration
- `agent.py`: Your agent's logic
- `Dockerfile`: How to build the image
- `requirements.txt`: Python dependencies

The template targets AWS, with memory and one model. Set `platform_config.account_id` to your account, and make sure `tags` satisfies the rules in your `agent-cli.yaml`.

### 2. Create the platform config

Create `agent-cli.yaml` in the directory you run the CLI from (or point to another file with `--config <path>`; it is not resolved relative to `--working-dir`):
This file specifies fixed resources, that agent deliveriables should not be able to edit. I.E Tags on resources which are required.

```yaml
tags:
  allow_extra_tags: false
  required:
    - name: environment
      options: [dev, prod]
    - name: team
      regex: "^[a-z-]+$"

build_config:
  system: docker
  image_repository:
    type: aws
    account_id: "123456789012"
    # Repository template prefix; defaults to ROOT (matches all repos)
    # creation_template: "agents"

deployment_config:
  tool: tofu
  state_location:
    type: s3
    bucket: "my-state-bucket"
    region: "us-east-1"

logging:
  level: info
```

### 3. Deploy to AWS

For the first deploy, your AWS account must have an ECR repository creation template. Create the default one:

```bash
aws ecr create-repository-creation-template \
  --prefix "ROOT" \
  --applied-for '["CREATE_ON_PUSH"]' \
  --region us-east-1
```

Then deploy your agent. `deploy` builds, pushes and applies in one step:

```bash
agent-deployment-cli deploy --tag v1.0 --yes
```

Or run each stage yourself:

```bash
agent-deployment-cli build --tag v1.0
agent-deployment-cli push --tag v1.0
agent-deployment-cli apply --tag v1.0
```

## Commands

### `validate`

Check the working directory and agent config for correctness before doing anything else.

```bash
agent-deployment-cli validate
```

### `init`

Create template files for a new agent project. Files go in `--working-dir` (default: `.`).

```bash
agent-deployment-cli init --working-dir ./my-agent
```

### `build`

Build the agent container image. Uses the platform from `agent.yaml` to determine image architecture.

```bash
agent-deployment-cli build --tag v1.0
```

### `push`

Push the already-built image to the platform's registry. For AWS, this triggers ECR's repository creation template, which applies any admin-set tags, encryption, or policies. For Azure and local deployments, this is a no-op.

```bash
agent-deployment-cli push --tag v1.0
```

### `plan`

Preview infrastructure changes. Shows what Terraform will create or modify.

```bash
agent-deployment-cli plan --tag v1.0
```

### `apply`

Apply the infrastructure changes. Requires confirmation unless `--yes` is passed (useful in CI).

```bash
agent-deployment-cli apply --tag v1.0
agent-deployment-cli apply --tag v1.0 --yes  # CI-friendly
```

### `deploy`

Build, push, and apply in one command.

```bash
agent-deployment-cli deploy --tag v1.0
```

### `destroy`

Remove all deployed infrastructure. Leaves the ECR repository behind so the image isn't lost.

```bash
agent-deployment-cli destroy --yes
```

## Configuration

### Platform Config (`agent-cli.yaml`)

#### Tags

Enforce tags on all deployed agents:

```yaml
tags:
  allow_extra_tags: false
  required:
    - name: environment
      options: [dev, prod]  # Enum validation
    - name: cost_center
      regex: "^CC-[0-9]{4}$"  # Regex validation
    - name: team  # No validation, any value works
```

On AWS, the agent's `tags` are set as the provider's `default_tags`, so every taggable resource Terraform creates gets them. The ECR repository is created by the push instead, so `push` and `deploy` tag it afterwards (needs `ecr:TagResource`). Tags on the repository overwrite creation template tags with the same key. Deploying also needs permission to tag the resources, such as `iam:TagRole` and `iam:TagPolicy`.

#### Build Configuration

```yaml
build_config:
  system: docker  # or: podman
  image_repository:
    type: aws
    account_id: "123456789012"
    creation_template: "agents"  # Optional; defaults to ROOT
```

For AWS, the `creation_template` prefix should match an existing ECR repository creation template in your account. The template determines how new repositories are configured (tags, encryption, lifecycle policies, etc.).

#### Deployment Configuration

**AWS:**

```yaml
deployment_config:
  tool: tofu  # or: terraform
  state_location:
    type: s3
    bucket: "my-state-bucket"
    region: "us-east-1"
```

S3 state is locked with a lock file (`<key>.tflock`) next to the state, which needs OpenTofu or Terraform 1.10 or later. The deploying identity needs `s3:GetObject`, `s3:PutObject` and `s3:DeleteObject` on the lock file.

**Azure (experimental, not fully implemented yet):**

```yaml
deployment_config:
  tool: tofu
  state_location:
    type: s3  # or local
    bucket: "my-state-bucket"  # required when type is s3
    region: "us-east-1"        # required when type is s3
```

**Local (Docker):**

```yaml
deployment_config:
  tool: tofu
  state_location:
    type: local  # state stays in .terraform/
```

### Agent Configuration (`agent.yaml`)

```yaml
platform_config:
  provider: aws
  region: us-east-1
  account_id: "123456789012"

agent_config:
  name: my_agent
  runtime_type: Agent # or McpServer
  network_mode: Public # or Private
  env_vars:
    DEBUG: "true"
    LOG_LEVEL: "info"  # Plain config only. Do not put secrets here (see below)

memory_config:
  expiry_duration: 15  # Minutes
  strategy: semantic

models:
  - name: primary
    model: apac.amazon.nova-lite-v1:0
  - name: fallback
    model: apac.amazon.nova-micro-v1:0

tags:
  environment: dev
  team: agents
  cost_center: CC-1234
```

For Azure (Foundry), `platform_config` needs `region`, `resource_group_id` and `acr_id`. All three are required; parsing fails if one is missing. Memory and LLM config are not yet implemented for Azure, so omit those sections.

```yaml
platform_config:
  provider: azure
  region: swedencentral
  resource_group_id: /subscriptions/<subscription-id>/resourceGroups/<resource-group>
  acr_id: /subscriptions/<subscription-id>/resourceGroups/<resource-group>/providers/Microsoft.ContainerRegistry/registries/<registry-name>

agent_config:
  name: my-agent
  env_vars:
    DEBUG: "true"

tags:
  environment: dev
  team: agents
  cost_center: CC-1234
```

#### Models (AWS)

List as many models as the agent needs under `models`. Each gets its own application inference profile, and the profile ARN is passed to the agent as `MODEL_<NAME>`:

```python
model_id = os.environ["MODEL_PRIMARY"]
```

- `name` is required and unique (case-insensitive): letters, numbers and single underscores.
- `model` is a system inference profile ID, such as `apac.amazon.nova-lite-v1:0`. It must be available in the agent's region.
- `env_vars` must not define the same `MODEL_<NAME>` variables.

#### Runtime permissions (AWS)

Every runtime role gets the ECR permissions below. Each agent controls the rest with `observability`:

| Permission | Purpose | Scope | Granted |
| --- | --- | --- | --- |
| `ecr:GetAuthorizationToken` | Sign in to ECR | `*` | Always |
| `ecr:BatchGetImage`, `ecr:GetDownloadUrlForLayer` | Pull the agent's image | Its repository | Always |
| `logs:CreateLogGroup`, `logs:DescribeLogStreams` | Set up runtime logs | AgentCore runtime log groups | `logs` (default on) |
| `logs:CreateLogStream`, `logs:PutLogEvents` | Write logs | Streams in those groups | `logs` (default on) |
| `xray:PutTraceSegments`, `xray:PutTelemetryRecords` | Send traces | `*` | `tracing` (default off) |
| `xray:GetSamplingRules`, `xray:GetSamplingTargets` | Decide which requests to trace | `*` | `tracing` (default off) |
| `cloudwatch:PutMetricData` | Publish metrics | `bedrock-agentcore` namespace | `metrics` (default off) |

```yaml
# agent.yaml (these are the defaults)
observability:
  logs: true      # CloudWatch Logs
  tracing: false  # X-Ray
  metrics: false  # CloudWatch metrics
```

`memory_config` and `models` add access to that memory and those models. Declare anything else in `agent.yaml`:

```yaml
permissions:
  - actions: [s3:GetObject]
    resources: ["arn:aws:s3:::my-docs/*"]
  - actions: [secretsmanager:GetSecretValue]
    resources: ["arn:aws:secretsmanager:${region}:${account_id}:secret:my_agent/*"]
```

The CLI puts no limit on `permissions`. What an agent can be granted depends on what the identity running the deploy is allowed to do in IAM.

#### Secrets in `env_vars`

> **Warning:** Every value in `env_vars` is written into the Terraform/OpenTofu configuration and therefore into the **Terraform state**, in plain text. This applies to all platforms (AWS, Azure and local).

Anyone who can read the state can read these values. That includes the S3 bucket or local `.terraform/` directory used for state, state backups, and `plan` output that is logged or stored in CI.

- Do **not** put API keys, passwords, tokens or other credentials in `env_vars`.
- Use `env_vars` for non-sensitive configuration only, such as log levels, feature flags and endpoints.
- Keep secrets in a secrets manager (for example AWS Secrets Manager or Azure Key Vault) and have the agent fetch them at runtime, passing only the secret's name or ARN in `env_vars`.
- If you must store a secret in `env_vars`, restrict access to the state backend, enable encryption at rest, and treat the state file as sensitive.
- If a secret was already deployed this way, rotate it. Removing it from `agent.yaml` does not remove it from earlier state versions.

The CLI does not yet have built-in support for referencing a secrets manager.

## Supported Platforms

### AWS (Bedrock AgentCore)

Deploys an `aws_bedrockagentcore_agent_runtime` with:
- ECR image repository (created on first push via template)
- IAM execution role with [minimal default permissions](#runtime-permissions-aws), plus any you declare
- Optional short-term and long-term memory
- Optional application inference profiles for each entry in `models`, passed to the agent as `MODEL_<NAME>`

Requirements:
- AWS CLI authenticated
- ECR repository creation template in the account
- `ecr:CreateRepository` and `ecr:TagResource` permissions for the first push

### Azure (Foundry) — Experimental

> **Experimental:** Azure support is incomplete and may change or break between releases. Do not rely on it for production deployments. The CLI logs a warning whenever an Azure platform is used.

Deploys an `azapi_data_plane_resource` agent with:
- Azure Container Registry integration
- Foundry project and capability host setup

(Memory and LLM configuration not yet implemented for Azure.)

### Local (Docker)

Builds and runs the agent in Docker on the local machine. No push or cloud infrastructure required—Terraform manages only the local container.

Useful for testing and development.

## Workflow Examples

### Development (local)

```bash
# Start a local dev deployment
agent-deployment-cli deploy --tag dev

# Make changes and redeploy
agent-deployment-cli build --tag dev
agent-deployment-cli deploy --tag dev --yes
```

### Staging (AWS with preview)

```bash
# Build and push
agent-deployment-cli build --tag v1.0-rc1
agent-deployment-cli push --tag v1.0-rc1

# Review infrastructure changes
agent-deployment-cli plan --tag v1.0-rc1

# Apply when ready
agent-deployment-cli apply --tag v1.0-rc1
```

### CI/CD (non-interactive)

```bash
#!/bin/bash
set -e

# Requires AWS authentication and an ECR template
agent-deployment-cli validate
agent-deployment-cli build --tag $GIT_SHA
agent-deployment-cli push --tag $GIT_SHA
agent-deployment-cli deploy --tag $GIT_SHA --yes
```

## Preflight Checks

Before running any command, the CLI validates:

- **Build**: Dockerfile exists, container tool is installed, buildx available (Docker), QEMU enabled for cross-arch (if needed)
- **Push**: Repository template exists (AWS), caller has permissions to create repos (AWS), registry login tool is available
- **Apply**: Terraform/OpenTofu is installed and responsive

If a check fails, all failures are reported together so you can fix them all at once.

## Troubleshooting

### "Platform has no image registry. Skipping push"

This happens on the local platform, which is expected—there's nowhere to push to.

### "Platform needs no registry login. Skipping"

Also expected on local. For AWS or Azure, it means you're not configured for a push (the platform doesn't generate a push spec unless you ask for it in later versions).

### "Could not describe the repository creation template (needs ecr:DescribeRepositoryCreationTemplates)"

Your AWS identity doesn't have permission to list ECR templates. Add the action to your IAM policy:

```json
{
  "Effect": "Allow",
  "Action": "ecr:DescribeRepositoryCreationTemplates",
  "Resource": "*"
}
```

### "Building for linux/arm64 on a amd64 host needs QEMU emulation"

For cross-platform builds (e.g., building an ARM image on x86), QEMU must be registered:

```bash
# Fedora / RHEL
sudo dnf install qemu-user-static

# Ubuntu / Debian
sudo apt-get install qemu-user-static
```

## License

Licensed under the Apache License, Version 2.0 (LICENSE or http://www.apache.org/licenses/LICENSE-2.0).
See the LICENSE file or the link for the full text.

## Development

```bash
cargo build
cargo test
cargo run -- --help
```

The codebase is split into:

- `src/cli`: Command-line interface and argument parsing
- `src/config_parser`: Platform and deployment configuration
- `src/build`: Container image building (Docker/Podman)
- `src/deployment`: Terraform/OpenTofu orchestration
- `src/preflight`: Pre-flight environment checks

