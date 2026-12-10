# Intent: cluster info

Drafted from the user's request in a session, for the product owner to confirm. Status: draft.
Parent: [../intent.md](../intent.md).

## Problem
- Before acting on what they see, users need to know exactly which cluster it is: its API server and Kubernetes version. Today that means `kubectl version` and reading the kubeconfig.

## Affected users
Same as the parent intent.

## Constraints
Same as the parent intent. Credentials in the kubeconfig are never shown.
