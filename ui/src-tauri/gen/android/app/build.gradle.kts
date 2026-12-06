import java.util.Properties

plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
    id("rust")
}

val tauriProperties = Properties().apply {
    val propFile = file("tauri.properties")
    if (propFile.exists()) {
        propFile.inputStream().use { load(it) }
    }
}

// The signing key lives outside the repository, which is public. Until S7b
// the file and its keys had Portuguese names; those still work.
val signing = Properties().apply {
    val config = "${System.getProperty("user.home")}/.config/pombo-correio"
    val signingFile = System.getenv("POMBO_SIGNING")?.let { file(it) }
        ?: listOf("signing.properties", "assinatura.properties").map { file("$config/$it") }.firstOrNull { it.exists() }
    if (signingFile != null && signingFile.exists()) {
        signingFile.inputStream().use { load(it) }
    }
}
fun signingValue(key: String, old: String): String? = signing.getProperty(key) ?: signing.getProperty(old)

android {
    compileSdk = 36
    namespace = "pt.pombo.correio"
    defaultConfig {
        // Cleartext (HTTP) allowed: transfers use plain HTTP on the LAN, and the
        // content is already end-to-end encrypted in our layer. In release too,
        // or transfers would stop in the final build.
        manifestPlaceholders["usesCleartextTraffic"] = "true"
        manifestPlaceholders["label"] = "@string/app_name"
        applicationId = "pt.pombo.correio"
        // Android 8: Tauri's Jackson does not start on 7.
        minSdk = 26
        targetSdk = 36
        versionCode = tauriProperties.getProperty("tauri.android.versionCode", "1").toInt()
        versionName = tauriProperties.getProperty("tauri.android.versionName", "1.0")
    }
    signingConfigs {
        signingValue("file", "ficheiro")?.let { store ->
            create("release") {
                storeFile = file(store)
                storePassword = signingValue("password", "senha")
                keyAlias = signingValue("alias", "alcunha")
                keyPassword = signingValue("password", "senha")
            }
        }
    }
    buildTypes {
        getByName("debug") {
            applicationIdSuffix = ".debug"
            manifestPlaceholders["usesCleartextTraffic"] = "true"
            isDebuggable = true
            isJniDebuggable = true
            isMinifyEnabled = false
            packaging {                jniLibs.keepDebugSymbols.add("*/arm64-v8a/*.so")
                jniLibs.keepDebugSymbols.add("*/armeabi-v7a/*.so")
                jniLibs.keepDebugSymbols.add("*/x86/*.so")
                jniLibs.keepDebugSymbols.add("*/x86_64/*.so")
            }
        }
        getByName("release") {
            // Without the key, the APK comes out unsigned (the CI case).
            signingConfig = signingConfigs.findByName("release")
            // Test variant (`scripts/apk.sh --test`): another package, to live
            // alongside the installed app, and inspectable with `adb run-as`.
            // The Rust code is the same, optimized.
            System.getenv("POMBO_SUFFIX")?.let {
                applicationIdSuffix = it
                isDebuggable = true
                // To tell it apart from the installed one in the share sheet.
                manifestPlaceholders["label"] = "Pombo (teste)"
            }
            isMinifyEnabled = true
            proguardFiles(
                *fileTree(".") { include("**/*.pro") }
                    .plus(getDefaultProguardFile("proguard-android-optimize.txt"))
                    .toList().toTypedArray()
            )
        }
    }
    kotlinOptions {
        jvmTarget = "1.8"
    }
    buildFeatures {
        buildConfig = true
    }
}

rust {
    rootDirRel = "../../../"
}

dependencies {
    implementation("androidx.webkit:webkit:1.14.0")
    implementation("androidx.appcompat:appcompat:1.7.1")
    implementation("androidx.activity:activity-ktx:1.10.1")
    implementation("com.google.android.material:material:1.12.0")
    implementation("androidx.lifecycle:lifecycle-process:2.10.0")
    testImplementation("junit:junit:4.13.2")
    androidTestImplementation("androidx.test.ext:junit:1.1.4")
    androidTestImplementation("androidx.test.espresso:espresso-core:3.5.0")
}

apply(from = "tauri.build.gradle.kts")
