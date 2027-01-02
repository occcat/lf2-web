plugins {
    // It brings its own Kotlin.
    id("com.android.application") version "9.5.3"
}

// What tools/build_android.py has put together: the library, and for each app its game files and icon.
val parts = File(providers.gradleProperty("lf2.parts").get())
val build = providers.gradleProperty("lf2.build").getOrElse("1")
val commit = providers.gradleProperty("lf2.commit").getOrElse("0")

android {
    namespace = "lf2.shell"
    compileSdk = 36
    buildToolsVersion = "36.0.0"

    defaultConfig {
        minSdk = 26
        targetSdk = 36
        versionCode = build.toInt()
        versionName = commit
    }

    flavorDimensions += "game"
    productFlavors {
        for ((flavor, label) in listOf("lf2" to "LF2 Kate", "ntsd" to "LF2 NTSD")) {
            create(flavor) {
                dimension = "game"
                applicationId = "com.github.occcat.lf2web.$flavor"
                val hasIcon = parts.resolve("$flavor/res").isDirectory
                manifestPlaceholders["label"] = label
                manifestPlaceholders["icon"] =
                    if (hasIcon) "@mipmap/ic_launcher" else "@android:drawable/sym_def_app_icon"
            }
        }
    }
    sourceSets {
        getByName("main").jniLibs.directories += parts.resolve("lib").path
        for (flavor in listOf("lf2", "ntsd")) {
            getByName(flavor) {
                assets.directories += parts.resolve("$flavor/assets").path
                res.directories += parts.resolve("$flavor/res").path
            }
        }
    }
    buildTypes {
        release {
            // These apps go from hand to hand and not through a store. Who builds them signs them with
            // the key that the Android tools made on that computer.
            signingConfig = signingConfigs.getByName("debug")
        }
    }

    androidResources {
        // It is compressed already, and read from front to back.
        noCompress += "zip"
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
