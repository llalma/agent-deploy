terraform {
  required_providers {
    docker = {
      source = "kreuzwerker/docker"
      version = "~> 3.0"
    }
  }

  backend "s3" {
    bucket = "test-state-123456789012-ap-southeast-2-an"
    key = "test-agent-9/terraform.tfstate"
    region = "ap-southeast-2"
    encrypt = true
  }
}

provider "docker" {}
