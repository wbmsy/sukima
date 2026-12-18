import org.jetbrains.kotlin.gradle.dsl.JvmTarget

plugins {
    id("com.android.library")
    id("org.jetbrains.kotlin.android")
    // The widget is drawn with Glance (Compose).
    id("org.jetbrains.kotlin.plugin.compose")
}

android {
    namespace = "app.sukima.plugin"
    compileSdk = 36

    defaultConfig {
        // java.time and the Keystore AES/GCM key.
        minSdk = 26
        consumerProguardFiles("consumer-rules.pro")
    }

    buildFeatures {
        compose = true
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
}

kotlin {
    compilerOptions {
        jvmTarget = JvmTarget.JVM_17
    }
}

dependencies {
    // Home screen widget.
    implementation("androidx.glance:glance-appwidget:1.1.1")
    implementation("androidx.glance:glance-material3:1.1.1")
    // Google authorization (AuthorizationClient) for the Calendar API.
    implementation("com.google.android.gms:play-services-auth:21.4.0")
    implementation("androidx.activity:activity-ktx:1.10.1")
    implementation(project(":tauri-android"))
}
