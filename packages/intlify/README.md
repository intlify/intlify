# intlify

Write the UI text of an application in its source, and let Intlify localize it.

This package is private while the first increment of Intlify is built. Its root entry exports only the authoring intrinsics `intent`, `mf2`, and `noIntent`. A build integration replaces every call to them and removes the import, so none of them runs in an application; calling one that was not replaced throws.
