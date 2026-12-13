terraform {
  required_version = ">= 1.0"

  required_providers {
    azurerm = {
      source = "hashicorp/azurerm"
      version = "~> 4.0"
    }
    azapi = {
      source = "Azure/azapi"
      version = ">= 2.9.0, < 3.0.0"
    }
  }

  backend "s3" {
    bucket = "test-state-123456789012-ap-southeast-2-an"
    key = "test-agent-8/terraform.tfstate"
    region = "ap-southeast-2"
    encrypt = true
  }
}

provider "azurerm" {
  features {  }
}

provider "azapi" {}
