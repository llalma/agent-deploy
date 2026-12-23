use hcl::{Block, Body, Traversal, Variable};

use crate::config_parser::StateBackend;

/// Build a reference to an attribute of a `data` or `resource` block.
pub fn reference(block: &Block, attr: Option<&str>) -> Traversal {
    // Add the type of resource being referenced
    let mut builder = Traversal::builder(Variable::unchecked(block.identifier()));

    // Add each label
    for label in block.labels().iter() {
        builder = builder.attr(label.as_str());
    }

    // If a blank string is given just return the resource
    match attr {
        None => builder.build(),
        Some(a) => {
            // Split the attribute string by '.' to handle nested fields and list indices (e.g., "identity.0.principal_id")
            for part in a.split('.') {
                if let Ok(index) = part.parse::<usize>() {
                    builder = builder.index(index);
                } else {
                    builder = builder.attr(part);
                }
            }

            // return the reference to the resources
            builder.build()
        }
    }
}

/// Create terraform backend block
pub fn backend_hcl(state: &StateBackend, key: &str) -> Option<Body> {
    match state {
        StateBackend::Local => None,
        StateBackend::S3 { bucket, region } => Some(hcl::body!({
            terraform {
                // S3 lock files need at least this version
                required_version = ">= 1.10"
                backend "s3" {{
                    bucket  = (bucket)
                    key     = (key)
                    region  = (region)
                    encrypt = true
                    use_lockfile = true
                }}
            }
        })),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_reference() {
        let policy_document = hcl::block!({
            data "aws_iam_policy_document" "assume_role" {
                statement {
                    effect = "Allow"
                    actions = ["sts:AssumeRole"]
                }
            }
        });

        let iam_role_1 = hcl::block!({
            resource "aws_iam_role" "iam_role_1" {
                name = "role_1"
                assume_role_policy = (reference(&policy_document, Some("json")))
            }
        });

        let iam_role_2 = hcl::block!({
            resource "aws_iam_role" "iam_role_2" {
                name = (reference(&iam_role_1, Some("arn")))
            }
        });

        let body = hcl::Body::builder()
            .add_block(policy_document)
            .add_block(iam_role_1)
            .add_block(iam_role_2)
            .build();

        let expected: hcl::Body = hcl::from_str(
            r#"
            
            data "aws_iam_policy_document" "assume_role" {
                statement {
                    effect = "Allow"
                    actions = ["sts:AssumeRole"]
                }
            }

            resource "aws_iam_role" "iam_role_1" {
              name = "role_1"
              assume_role_policy = data.aws_iam_policy_document.assume_role.json
            }

            resource "aws_iam_role" "iam_role_2" {
              name = resource.aws_iam_role.iam_role_1.arn
            }
            "#,
        )
        .unwrap();

        assert_eq!(body, expected)
    }

    #[test]
    fn test_backend_local_has_no_block() {
        assert_eq!(
            backend_hcl(&StateBackend::Local, "agent/terraform.tfstate"),
            None
        );
    }

    #[test]
    fn test_backend_s3() {
        let state = StateBackend::S3 {
            bucket: "my-bucket".to_string(),
            region: "ap-southeast-2".to_string(),
        };

        let expected: Body = hcl::from_str(
            r#"
            terraform {
              required_version = ">= 1.10"
              backend "s3" {
                bucket  = "my-bucket"
                key     = "agent/terraform.tfstate"
                region  = "ap-southeast-2"
                encrypt = true
                use_lockfile = true
              }
            }
            "#,
        )
        .unwrap();

        assert_eq!(
            backend_hcl(&state, "agent/terraform.tfstate"),
            Some(expected)
        );
    }
}
