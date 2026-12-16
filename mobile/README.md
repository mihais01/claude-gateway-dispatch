# Claude Remote Control — Android app

Flutter Android companion for the Claude Remote Control Windows backend.

See [../docs/ANDROID.md](../docs/ANDROID.md) for requirements, build/signing instructions, features, and limitations.

Quick build (from repository root):

```powershell
pwsh -File scripts/setup-android-signing.ps1
pwsh -File scripts/build-android.ps1
```

Development:

```powershell
cd mobile
flutter pub get
flutter analyze
flutter test
```
