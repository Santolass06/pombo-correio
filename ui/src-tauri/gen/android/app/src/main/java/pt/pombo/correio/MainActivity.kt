package pt.pombo.correio

import android.Manifest
import android.content.ContentResolver
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.os.Bundle
import androidx.activity.enableEdgeToEdge
import androidx.core.content.IntentCompat

class MainActivity : TauriActivity() {
  override fun onCreate(savedInstanceState: Bundle?) {
    // Antes do super.onCreate (que arranca o Rust), para o ficheiro já lá estar
    // quando a interface montar e o for pedir.
    guardarPartilha(intent)

    // O nome que a pessoa reconhece é o das Definições ("Nome do dispositivo",
    // ex. "Tablet da sala"), só acessível por código Android. Escreve-se num
    // ficheiro ANTES do super.onCreate (que arranca o Rust), para o Rust o poder
    // ler ao criar/atualizar a identidade.
    try {
      val nome = android.provider.Settings.Global.getString(contentResolver, "device_name")
      if (!nome.isNullOrBlank()) {
        java.io.File(applicationInfo.dataDir, "nome-dispositivo").writeText(nome.trim())
      }
    } catch (_: Throwable) {
    }

    anotarLocalizacao()

    enableEdgeToEdge()
    super.onCreate(savedInstanceState)

    // O Android deixa de mostrar o diálogo depois de duas recusas.
    if (semLocalizacaoDeMedia()) {
      requestPermissions(arrayOf(Manifest.permission.ACCESS_MEDIA_LOCATION), 1)
    }

    // Arranca o foreground service que mantém a app a receber em segundo plano
    // (sem ele o Android de alguns fabricantes bloqueia as ligações de entrada) e segura o
    // MulticastLock do mDNS. Pára sozinho quando a app é retirada (stopWithTask).
    val servico = Intent(this, RecetorService::class.java)
    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
      startForegroundService(servico)
    } else {
      startService(servico)
    }
  }

  override fun onResume() {
    super.onResume()
    anotarLocalizacao()
  }

  override fun onRequestPermissionsResult(requestCode: Int, permissions: Array<String>, grantResults: IntArray) {
    super.onRequestPermissionsResult(requestCode, permissions, grantResults)
    anotarLocalizacao()
  }

  private fun semLocalizacaoDeMedia(): Boolean =
    Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q &&
      checkSelfPermission(Manifest.permission.ACCESS_MEDIA_LOCATION) != PackageManager.PERMISSION_GRANTED

  /**
   * Deixa dito em ficheiro se o Android vai apagar a localização das fotos e
   * vídeos que a app ler, para o Rust avisar antes de os enviar. Sem a
   * permissão, o ficheiro chega com o mesmo tamanho e outro conteúdo, e nenhuma
   * verificação nossa dá por isso.
   */
  private fun anotarLocalizacao() {
    try {
      val marca = java.io.File(applicationInfo.dataDir, "sem-localizacao")
      if (semLocalizacaoDeMedia()) marca.writeText("") else marca.delete()
    } catch (_: Throwable) {
    }
  }

  // A app é `singleTask`: já estando aberta, uma partilha não repete o onCreate,
  // chega por aqui. Corre antes do onResume, por isso o ficheiro está escrito
  // quando a WebView reaparece e pergunta.
  override fun onNewIntent(intent: Intent) {
    super.onNewIntent(intent)
    setIntent(intent)
    guardarPartilha(intent)
  }

  /**
   * Só aceita o que outra app entrega por `content://`. Um `file://`, ou o
   * fornecedor desta app, abrir-se-ia com as permissões dela: quem partilha
   * podia pedir assim o envio da própria identidade.
   */
  private fun deOutraApp(uri: Uri): Boolean =
    uri.scheme == ContentResolver.SCHEME_CONTENT &&
      uri.authority?.substringAfterLast('@') != "$packageName.fileprovider"

  /**
   * Deixa em ficheiro os URIs que outra app partilhou para cá, um por linha.
   *
   * O ficheiro descreve **sempre** o intent atual — um intent que não é partilha
   * apaga-o. A permissão de leitura de um `content://` de partilha vale só
   * enquanto esta atividade viver e não é persistível; um URI sobrevivente de
   * uma partilha nunca consumida seria usado numa sessão em que já não vale, e
   * falharia com um erro de permissão que ninguém saberia ler.
   */
  private fun guardarPartilha(intent: Intent?) {
    val uris: List<Uri> = when (intent?.action) {
      Intent.ACTION_SEND ->
        listOfNotNull(IntentCompat.getParcelableExtra(intent, Intent.EXTRA_STREAM, Uri::class.java))
      Intent.ACTION_SEND_MULTIPLE ->
        IntentCompat.getParcelableArrayListExtra(intent, Intent.EXTRA_STREAM, Uri::class.java)
          ?: emptyList()
      // Inclui a partilha de texto simples, que não traz EXTRA_STREAM: não há
      // ficheiro nenhum para enviar.
      else -> emptyList()
    }.filter(::deOutraApp)

    try {
      val ficheiro = java.io.File(applicationInfo.dataDir, "partilha-pendente")
      if (uris.isEmpty()) ficheiro.delete()
      else ficheiro.writeText(uris.joinToString("\n"))
    } catch (_: Throwable) {
    }
  }
}
