#!/usr/bin/env python3
from pathlib import Path

import yaml


ROOT_DIR = Path(__file__).resolve().parents[1]


def load_yaml_documents(path):
    with path.open(encoding="utf-8") as file:
        return [document for document in yaml.safe_load_all(file) if document]


base_documents = load_yaml_documents(ROOT_DIR / "deploy/k8s/base/deployment.yaml")
deployment = next(
    (
        document for document in base_documents
        if document.get("kind") == "Deployment"
        and document.get("metadata", {}).get("name") == "atomicip-api"
    ),
    None,
)
assert deployment is not None, "base must contain the atomicip-api Deployment"
staging = load_yaml_documents(
    ROOT_DIR / "deploy/k8s/overlays/staging/kustomization.yaml"
)[0]

pod_spec = deployment["spec"]["template"]["spec"]
constraints = pod_spec.get("topologySpreadConstraints", [])
expected_keys = {
    "topology.kubernetes.io/zone",
    "kubernetes.io/hostname",
}
assert {constraint["topologyKey"] for constraint in constraints} == expected_keys, (
    "Deployment must spread across zones and nodes"
)
assert len(constraints) == len(expected_keys), (
    "topology constraints must not be duplicated"
)
for constraint in constraints:
    assert constraint["maxSkew"] == 1, (
        f"{constraint['topologyKey']} must have maxSkew 1"
    )
    assert constraint["whenUnsatisfiable"] == "DoNotSchedule", (
        f"{constraint['topologyKey']} must be strict in the base"
    )
    assert constraint["labelSelector"]["matchLabels"] == {"app": "atomicip-api"}, (
        f"{constraint['topologyKey']} must select API replicas"
    )

patches = staging.get("patches", [])
staging_deployment_patches = [
    patch for patch in patches
    if patch.get("target", {}).get("kind") == "Deployment"
    and patch["target"].get("name") == "atomicip-api"
]
assert len(staging_deployment_patches) == 1, (
    "staging must have exactly one API Deployment patch for topology spread"
)
operations = yaml.safe_load(staging_deployment_patches[0]["patch"])
expected_paths = {
    "/spec/template/spec/topologySpreadConstraints/0/whenUnsatisfiable",
    "/spec/template/spec/topologySpreadConstraints/1/whenUnsatisfiable",
}
assert {
    operation["path"] for operation in operations
    if operation.get("op") == "replace"
    and operation.get("value") == "ScheduleAnyway"
} == expected_paths, "staging must set both topology constraints to ScheduleAnyway"

print("Topology spread checks passed")
