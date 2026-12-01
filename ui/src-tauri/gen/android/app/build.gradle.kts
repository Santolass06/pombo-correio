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

// A chave de assinatura vive fora do repositório, que é público.
val assinatura = Properties().apply {
    val caminho = System.getenv("POMBO_ASSINATURA")
        ?: "${System.getProperty("user.home")}/.config/pombo-correio/assinatura.properties"
    val ficheiro = file(caminho)
    if (ficheiro.exists()) {
        ficheiro.inputStream().use { load(it) }
    }
}

android {
    compileSdk = 36
    namespace = "pt.pombo.correio"
    defaultConfig {
        // Cleartext (HTTP) permitido: as transferências usam HTTP simples na LAN,
        // e o conteúdo já vai cifrado ponta-a-ponta na nossa camada. Também no
        // release — senão as transferências parariam na versão final.
        manifestPlaceholders["usesCleartextTraffic"] = "true"
        manifestPlaceholders["rotulo"] = "@string/app_name"
        applicationId = "pt.pombo.correio"
        minSdk = 24
        targetSdk = 36
        versionCode = tauriProperties.getProperty("tauri.android.versionCode", "1").toInt()
        versionName = tauriProperties.getProperty("tauri.android.versionName", "1.0")
    }
    signingConfigs {
        if (assinatura.containsKey("ficheiro")) {
            create("release") {
                storeFile = file(assinatura.getProperty("ficheiro"))
                storePassword = assinatura.getProperty("senha")
                keyAlias = assinatura.getProperty("alcunha")
                keyPassword = assinatura.getProperty("senha")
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
            // Sem a chave, o APK sai por assinar (é o caso na integração).
            signingConfig = signingConfigs.findByName("release")
            // Variante de teste (`scripts/apk.sh --teste`): outro pacote, para
            // conviver com a app instalada, e inspecionável por `adb run-as`.
            // O código Rust é o mesmo, otimizado.
            System.getenv("POMBO_SUFIXO")?.let {
                applicationIdSuffix = it
                isDebuggable = true
                // Para se distinguir da instalada na folha de partilha.
                manifestPlaceholders["rotulo"] = "Pombo (teste)"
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
// O Jackson que o Tauri traz (2.15) usa uma classe que só existe a partir do
// Android 8: no 7, que o `minSdk` promete, a app rebentava ao arrancar.
configurations.all {
    resolutionStrategy.eachDependency {
        if (requested.group.startsWith("com.fasterxml.jackson")) useVersion("2.14.3")
    }
}
