plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
}

android {
    namespace = "vn.castmanhinh.dienthoai"
    compileSdk = 36
    defaultConfig {
        applicationId = "vn.castmanhinh.dienthoai"
        minSdk = 29
        targetSdk = 36
        versionCode = 1
        versionName = "0.1"
    }
    // Khóa ký không nằm trong repo. Đặt KHOA_KY (đường dẫn .jks) và KHOA_KY_MAT_KHAU khi dựng bản phát hành.
    val keyFile = System.getenv("KHOA_KY")
    signingConfigs {
        if (keyFile != null) create("release") {
            storeFile = file(keyFile)
            storePassword = System.getenv("KHOA_KY_MAT_KHAU")
            keyAlias = "app"
            keyPassword = System.getenv("KHOA_KY_MAT_KHAU")
        }
    }
    buildTypes {
        release {
            isMinifyEnabled = true
            isShrinkResources = true
            proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"))
            signingConfig = signingConfigs.findByName("release")
        }
    }
    buildFeatures { buildConfig = true }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
    lint { disable += setOf("SetTextI18n", "HardcodedText") }
}

kotlin { compilerOptions { jvmTarget = org.jetbrains.kotlin.gradle.dsl.JvmTarget.JVM_17 } }

dependencies { testImplementation("junit:junit:4.13.2") }
