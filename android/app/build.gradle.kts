plugins {
    // It brings its own Kotlin.
    id("com.android.application") version "9.5.3"
}

android {
    namespace = "lf2.shell"
    compileSdk = 36
    buildToolsVersion = "36.0.0"

    defaultConfig {
        applicationId = "lf2.sample"
        minSdk = 26
        targetSdk = 36
        versionCode = 1
        versionName = "0.1.0"
    }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
    packaging {
        // The libraries stay uncompressed and aligned, so that they are mapped from the APK itself.
        jniLibs.useLegacyPackaging = false
    }
}

dependencies {
    // The C++ side of this version is inside of the crate android-activity 0.6.2.
    implementation("androidx.games:games-activity:4.4.0")
    implementation("androidx.appcompat:appcompat:1.7.1")
    implementation("androidx.core:core:1.16.0")
}
