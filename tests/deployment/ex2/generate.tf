
data "aws_iam_policy_document" "agent_memory" {
  statement {
    sid = "AgentCoreMemoryAccess"
    effect = "Allow"
    actions = [
      "bedrock-agentcore:CreateEvent",
      "bedrock-agentcore:GetEvent",
      "bedrock-agentcore:ListEvents",
      "bedrock-agentcore:DeleteEvent",
      "bedrock-agentcore:RetrieveMemoryRecords",
      "bedrock-agentcore:ListMemoryRecords",
      "bedrock-agentcore:GetMemoryRecord",
      "bedrock-agentcore:DeleteMemoryRecord"
    ]
    resources = [
      resource.aws_bedrockagentcore_memory.example.arn
    ]
  }
}

resource "aws_iam_policy" "agent_memory" {
  name = "BedrockAgentCoreMemoryUsagePolicy"
  description = "Grants the agent read/write permissions for short-term and long-term AgentCore memory."
  policy = data.aws_iam_policy_document.agent_memory.json
}

data "aws_iam_policy_document" "assume_role" {
  statement {
    effect = "Allow"
    actions = [
      "sts:AssumeRole"
    ]

    principals {
      type = "Service"
      identifiers = [
        "bedrock-agentcore.amazonaws.com"
      ]
    }
  }
}

resource "aws_iam_role" "iam_role" {
  name = "test-agent-runtime-role"
  assume_role_policy = data.aws_iam_policy_document.assume_role.json
}

resource "aws_iam_role_policy_attachment" "attachment-0" {
  role = resource.aws_iam_role.iam_role.arn
  policy_arn = resource.aws_iam_policy.agent_memory.arn
}
