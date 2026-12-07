# G2A Interaction Origin SDK for Unity (`com.g2a.interaction-origin` `0.0.1`)

Unity bridge source package for the **G2A `V0.0.1`** specification.

## Compatibility status

This package is **not currently a standalone, verified Unity 2021.3 installation**.
The repository's `G2A.InteractionOrigin` core targets `net8.0`; its build output
is not a compatible Unity 2021.3 core assembly. The package metadata's `unity`
field is an intended minimum editor version, not proof of compatibility.
A Unity-compatible core target and its dependencies must be supplied and tested
in the editor before using this bridge. A .NET self-test or compilation with
Unity stubs does not establish editor/runtime compatibility.

## Installation in Unity Editor

1. Open **Window -> Package Manager**.
2. Click **`+` -> Add package from tarball...** and select `com.g2a.interaction-origin-0.0.1.tgz` (or **Add package from disk...** after extracting `g2a-origin-unity-upm-v0.0.1.zip` and choosing `package.json`).
3. Add `G2AUnityOriginBridge` to a GameObject and `G2ASpatialInteractable` to interactive scene props.
