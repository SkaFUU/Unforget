import org.jetbrains.kotlin.gradle.dsl.JvmTarget

plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
}

android {
    compileSdk = 36
    namespace = "com.skafuu.unforget.tv"
    defaultConfig {
        applicationId = "com.skafuu.unforget.tv"
        minSdk = 24
        targetSdk = 36
        versionCode = 10300
        versionName = "1.3.0"
    }
    // Unterschrift wie die Handy-App: Schlüssel nur über Umgebungsvariablen, nie im Repo
    signingConfigs {
        create("release") {
            System.getenv("UNFORGET_KEYSTORE")?.let { ks ->
                storeFile = file(ks)
                storePassword = System.getenv("UNFORGET_KEYSTORE_PASS")
                keyAlias = "unforget"
                keyPassword = System.getenv("UNFORGET_KEYSTORE_PASS")
            }
        }
    }
    buildTypes {
        getByName("release") {
            if (System.getenv("UNFORGET_KEYSTORE") != null) {
                signingConfig = signingConfigs.getByName("release")
            }
            isMinifyEnabled = true
            proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"), "proguard-rules.pro")
        }
    }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_1_8
        targetCompatibility = JavaVersion.VERSION_1_8
    }
}

kotlin {
    compilerOptions {
        jvmTarget = JvmTarget.JVM_1_8
    }
}

// keine Bibliotheken außer Kotlin: klein, wenig zu pflegen
dependencies {
    testImplementation("junit:junit:4.13.2")
}
