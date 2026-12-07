plugins {
    id("com.android.application")
    id("dev.flutter.flutter-gradle-plugin")
}

android {
    namespace = "dev.jagnar.mobile"
    compileSdk = flutter.compileSdkVersion
    ndkVersion = flutter.ndkVersion

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    defaultConfig {
        // The Play Store's id for the app: never changes once published.
        applicationId = "dev.jagnar.mobile"
        minSdk = flutter.minSdkVersion
        targetSdk = flutter.targetSdkVersion
        // From pubspec.yaml's version (build-name+build-number).
        versionCode = flutter.versionCode
        versionName = flutter.versionName
    }

    // The Play Store upload key lives in the private publisher folder, never here. scripts/play-store.mjs hands its
    // place over in JAGNAR_UPLOAD_KEYSTORE and its password in JAGNAR_UPLOAD_KEY_PASS; without them a release build
    // is signed with the debug key (fine for tests, refused by the Play Store).
    val uploadStore = System.getenv("JAGNAR_UPLOAD_KEYSTORE")?.takeIf { it.isNotBlank() }
    val uploadPass = System.getenv("JAGNAR_UPLOAD_KEY_PASS")?.takeIf { it.isNotBlank() }
    signingConfigs {
        if (uploadStore != null && uploadPass != null) {
            create("upload") {
                storeFile = file(uploadStore)
                storeType = "pkcs12"
                storePassword = uploadPass
                keyAlias = "upload"
                keyPassword = uploadPass
            }
        }
    }

    buildTypes {
        release {
            signingConfig = signingConfigs.findByName("upload") ?: signingConfigs.getByName("debug")
        }
    }
}

kotlin {
    compilerOptions {
        jvmTarget = org.jetbrains.kotlin.gradle.dsl.JvmTarget.JVM_17
    }
}

flutter {
    source = "../.."
}
