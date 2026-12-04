package com.transfile.oneplus

import android.content.Intent
import android.net.Uri
import android.os.Bundle
import android.widget.Toast
import androidx.appcompat.app.AlertDialog
import androidx.appcompat.app.AppCompatActivity
import com.journeyapps.barcodescanner.ScanContract
import com.journeyapps.barcodescanner.ScanOptions
import com.transfile.oneplus.databinding.ActivitySettingsBinding
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

class SettingsActivity : AppCompatActivity() {

    private lateinit var binding: ActivitySettingsBinding
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main)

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

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        binding = ActivitySettingsBinding.inflate(layoutInflater)
        setContentView(binding.root)

        syncUiFromPrefs()

        binding.btnBack.setOnClickListener { finish() }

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

        binding.switchImageBitmap.setOnCheckedChangeListener { _, checked ->
            Prefs.setImageAsBitmap(this, checked)
        }

        binding.btnSaveConfig.setOnClickListener {
            saveManualConfig()
            testPing()
        }

        binding.btnTestPing.setOnClickListener {
            saveManualConfig()
            testPing()
        }

        binding.btnUpdate.setOnClickListener { checkForUpdates() }
    }

    override fun onDestroy() {
        scope.cancel()
        super.onDestroy()
    }

    private fun syncUiFromPrefs() {
        binding.edtHost.setText(Prefs.getActiveHost(this))
        binding.edtPort.setText(Prefs.getPort(this).toString())
        binding.edtToken.setText(Prefs.getToken(this))
        binding.switchImageBitmap.isChecked = Prefs.isImageAsBitmap(this)
    }

    private fun saveManualConfig() {
        val host = binding.edtHost.text?.toString().orEmpty().trim()
        val port = binding.edtPort.text?.toString()?.toIntOrNull() ?: 8787
        val token = binding.edtToken.text?.toString().orEmpty().trim()
        Prefs.saveManual(this, host, port, token)
    }

    private fun testPing() {
        binding.txtSettingsStatus.text = "Checking..."
        scope.launch {
            val reachable = withContext(Dispatchers.IO) {
                TransFileClient.resolveReachableHost(this@SettingsActivity)
            }
            binding.txtSettingsStatus.text = if (reachable != null) {
                "Connected · $reachable"
            } else {
                "Unreachable"
            }
        }
    }

    private fun discoverPc() {
        binding.txtSettingsStatus.text = "Searching..."
        scope.launch {
            val found = withContext(Dispatchers.IO) { TransFileClient.discoverOnLan() }
            if (found.isEmpty()) {
                binding.txtSettingsStatus.text = "No PC found"
                return@launch
            }
            if (found.size == 1) {
                val pc = found[0]
                binding.edtHost.setText(pc.ip)
                binding.edtPort.setText(pc.port.toString())
                saveManualConfig()
                binding.txtSettingsStatus.text = "Found ${pc.hostname}"
            } else {
                val labels = found.map { "${it.hostname} (${it.ip}:${it.port})" }.toTypedArray()
                AlertDialog.Builder(this@SettingsActivity)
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

    private fun checkForUpdates() {
        binding.btnUpdate.isEnabled = false
        binding.txtSettingsStatus.text = "Checking update..."
        scope.launch {
            val result = withContext(Dispatchers.IO) { Updater.checkLatest() }
            when (result) {
                is UpdateCheckResult.UpToDate -> {
                    binding.txtSettingsStatus.text = "Up to date · ${result.currentVersion}"
                }
                is UpdateCheckResult.OpenBrowser -> {
                    binding.txtSettingsStatus.text = "Settings"
                    startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(result.url)))
                }
                is UpdateCheckResult.Available -> {
                    binding.txtSettingsStatus.text = "Downloading ${result.tag}..."
                    val file = withContext(Dispatchers.IO) {
                        Updater.downloadApk(this@SettingsActivity, result.apkUrl) { pct ->
                            runOnUiThread {
                                binding.txtSettingsStatus.text = "Downloading ${result.tag} · $pct%"
                            }
                        }
                    }
                    if (file != null) {
                        binding.txtSettingsStatus.text = "Ready · ${result.tag}"
                        Updater.installApk(this@SettingsActivity, file)
                    } else {
                        binding.txtSettingsStatus.text = "Download failed"
                    }
                }
                is UpdateCheckResult.Error -> {
                    binding.txtSettingsStatus.text = result.message
                }
            }
            binding.btnUpdate.isEnabled = true
        }
    }
}
