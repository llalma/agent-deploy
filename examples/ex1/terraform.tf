terraform {
  required_version = ">= 1.0"

  backend "s3" {
    bucket = "test-state-123456789012-ap-southeast-2-an"
    key = "test_agent/terraform.tfstate"
    region = "ap-southeast-2"
    encrypt = true
  }
}

provider "aws" {
  region = "ap-southeast-2"
}
