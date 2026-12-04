package com.transfile.oneplus

import android.Manifest
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.widget.Toast
import androidx.activity.result.contract.ActivityResultContracts
import androidx.appcompat.app.AlertDialog
import androidx.appcompat.app.AppCompatActivity
import androidx.core.content.ContextCompat
import com.journeyapps.barcodescanner.ScanContract
import com.journeyapps.barcodescanner.ScanOptions
import com.transfile.oneplus.databinding.ActivityMainBinding
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

class MainActivity : AppCompatActivity() {

    private lateinit var binding: ActivityMainBinding
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main)
    private var pendingTarget: String = "clipboard"

    private val qrLauncher = registerForActivityResult(ScanContract()) { result ->
        val raw = result.contents ?: return@registerForActivityResult
        val parsed = Prefs.parseQrPayload(raw)
        if (parsed == null) {
            Toast.makeText(this, "Invalid QR", Toast.LENGTH_LONG).show()
            return@registerForActivityResult
        }
        Prefs.savePair(this, parsed)
        syncUiFromPrefs()
        Toast.makeText(this, "Paired · ${parsed.name}", Toast.LENGTH_SHORT).show()
        testPing()
    }

    private val filePickerLauncher = registerForActivityResult(
        ActivityResultContracts.OpenMultipleDocuments()
    ) { uris: List<Uri> ->
        if (uris.isEmpty()) return@registerForActivityResult
        if (!ensureConfigured()) return@registerForActivityResult
        val svcIntent = Intent(this, UploadService::class.java).apply {
            putExtra(UploadService.EXTRA_TARGET, pendingTarget)
            putParcelableArrayListExtra(UploadService.EXTRA_URIS, ArrayList(uris))
            addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
        }
        ContextCompat.startForegroundService(this, svcIntent)
        Toast.makeText(this, "Sending ${uris.size}...", Toast.LENGTH_SHORT).show()
    }

    private val notifPermLauncher = registerForActivityResult(
        ActivityResultContracts.RequestPermission()
    ) { _ -> }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        binding = ActivityMainBinding.inflate(layoutInflater)
        setContentView(binding.root)

        requestNotificationPermissionIfNeeded()
        syncUiFromPrefs()

        binding.btnScanQr.setOnClickListener {
            val opts = ScanOptions().apply {
                setDesiredBarcodeFormats(ScanOptions.QR_CODE)
                setPrompt("")
                setBeepEnabled(false)
                setOrientationLocked(false)
            }
            qrLauncher.launch(opts)
        }

        binding.btnDiscover.setOnClickListener { discoverPc() }
        binding.btnUpdate.setOnClickListener { checkForUpdates() }

        binding.switchImageBitmap.setOnCheckedChangeListener { _, checked ->
            Prefs.setImageAsBitmap(this, checked)
        }

        binding.btnPickToClipboard.setOnClickListener {
            if (!ensureConfigured()) return@setOnClickListener
            pendingTarget = "clipboard"
            filePickerLauncher.launch(arrayOf("*/*"))
        }

        binding.btnPickToFolder.setOnClickListener {
            if (!ensureConfigured()) return@setOnClickListener
            pendingTarget = "folder"
            filePickerLauncher.launch(arrayOf("*/*"))
        }

        binding.btnSendTextClipboard.setOnClickListener { sendText("clipboard") }
        binding.btnSendTextFolder.setOnClickListener { sendText("folder") }

        binding.btnSaveConfig.setOnClickListener {
            saveManualConfig()
            testPing()
        }

        binding.btnTestPing.setOnClickListener {
            saveManualConfig()
            testPing()
        }
    }

    override fun onDestroy() {
        scope.cancel()
        super.onDestroy()
    }

    private fun requestNotificationPermissionIfNeeded() {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            if (ContextCompat.checkSelfPermission(this, Manifest.permission.POST_NOTIFICATIONS)
                != PackageManager.PERMISSION_GRANTED
            ) {
                notifPermLauncher.launch(Manifest.permission.POST_NOTIFICATIONS)
            }
        }
    }

    private fun syncUiFromPrefs() {
        binding.edtHost.setText(Prefs.getActiveHost(this))
        binding.edtPort.setText(Prefs.getPort(this).toString())
        binding.edtToken.setText(Prefs.getToken(this))
        binding.switchImageBitmap.isChecked = Prefs.isImageAsBitmap(this)

        binding.txtStatus.text = if (Prefs.isConfigured(this)) {
            "${Prefs.getPcName(this)} · ${Prefs.getActiveHost(this)}:${Prefs.getPort(this)}"
        } else {
            "Not paired"
        }
    }

    private fun saveManualConfig() {
        val host = binding.edtHost.text?.toString().orEmpty().trim()
        val port = binding.edtPort.text?.toString()?.toIntOrNull() ?: 8787
        val token = binding.edtToken.text?.toString().orEmpty().trim()
        Prefs.saveManual(this, host, port, token)
        syncUiFromPrefs()
    }

    private fun ensureConfigured(): Boolean {
        if (Prefs.isConfigured(this)) return true
        Toast.makeText(this, "Pair with PC first", Toast.LENGTH_LONG).show()
        return false
    }

    private fun testPing() {
        binding.txtStatus.text = "Checking..."
        scope.launch {
            val reachable = withContext(Dispatchers.IO) {
                TransFileClient.resolveReachableHost(this@MainActivity)
            }
            binding.txtStatus.text = if (reachable != null) {
                "Connected · $reachable:${Prefs.getPort(this@MainActivity)}"
            } else {
                "Unreachable"
            }
        }
    }

    private fun discoverPc() {
        binding.txtStatus.text = "Searching..."
        scope.launch {
            val found = withContext(Dispatchers.IO) { TransFileClient.discoverOnLan() }
            if (found.isEmpty()) {
                binding.txtStatus.text = "No PC found"
                return@launch
            }
            if (found.size == 1) {
                val pc = found[0]
                binding.edtHost.setText(pc.ip)
                binding.edtPort.setText(pc.port.toString())
                saveManualConfig()
                binding.txtStatus.text = "Found ${pc.hostname} · ${pc.ip}"
            } else {
                val labels = found.map { "${it.hostname} (${it.ip}:${it.port})" }.toTypedArray()
                AlertDialog.Builder(this@MainActivity)
                    .setTitle("Select PC")
                    .setItems(labels) { _, idx ->
                        val pc = found[idx]
                        binding.edtHost.setText(pc.ip)
                        binding.edtPort.setText(pc.port.toString())
                        saveManualConfig()
                    }
                    .show()
            }
        }
    }

    private fun sendText(target: String) {
        if (!ensureConfigured()) return
        val text = binding.edtText.text?.toString().orEmpty()
        if (text.isBlank()) {
            Toast.makeText(this, "Empty text", Toast.LENGTH_SHORT).show()
            return
        }
        binding.txtStatus.text = "Sending..."
        scope.launch {
            val outcome = withContext(Dispatchers.IO) {
                TransFileClient.sendText(this@MainActivity, text, target)
            }
            binding.txtStatus.text = outcome.message
            Toast.makeText(this@MainActivity, outcome.message, Toast.LENGTH_SHORT).show()
            if (outcome.ok) binding.edtText.setText("")
        }
    }

    private fun checkForUpdates() {
        binding.btnUpdate.isEnabled = false
        binding.txtStatus.text = "Checking update..."
        scope.launch {
            val result = withContext(Dispatchers.IO) { Updater.checkLatest() }
            when (result) {
                is UpdateCheckResult.UpToDate -> {
                    binding.txtStatus.text = "Up to date · ${result.currentVersion}"
                }
                is UpdateCheckResult.OpenBrowser -> {
                    binding.txtStatus.text = "Open GitHub Releases"
                    startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(result.url)))
                }
                is UpdateCheckResult.Available -> {
                    binding.txtStatus.text = "Downloading ${result.tag}..."
                    val file = withContext(Dispatchers.IO) {
                        Updater.downloadApk(this@MainActivity, result.apkUrl) { pct ->
                            runOnUiThread {
                                binding.txtStatus.text = "Downloading ${result.tag} · $pct%"
                            }
                        }
                    }
                    if (file != null) {
                        binding.txtStatus.text = "Ready · ${result.tag}"
                        Updater.installApk(this@MainActivity, file)
                    } else {
                        binding.txtStatus.text = "Download failed"
                    }
                }
                is UpdateCheckResult.Error -> {
                    binding.txtStatus.text = result.message
                }
            }
            binding.btnUpdate.isEnabled = true
        }
    }
}
