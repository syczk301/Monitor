package com.monitor.intelligentflow.ui.screens

import com.monitor.intelligentflow.AppConfig
import com.monitor.intelligentflow.TransportMode
import com.monitor.intelligentflow.mergeConnectionDraft
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.*
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

data class AppUiState(
    val config: AppConfig = AppConfig(),
    val isConfigured: Boolean = false,
    val isChecking: Boolean = false,
    val errorMessage: String? = null,
    val lastHealthSummary: String? = null,
    val networkStatus: com.monitor.intelligentflow.network.NetworkStatus = com.monitor.intelligentflow.network.NetworkStatus(),
    val switching: Boolean = false,
    val systemRemote: Boolean = false,
    val updateStatus: com.monitor.intelligentflow.update.UpdateStatus = com.monitor.intelligentflow.update.UpdateStatus()
)

@Composable
fun SettingsScreen(uiState: AppUiState, onSave: (AppConfig) -> Unit,
    onCheckUpdate: () -> Unit, onInstallUpdate: () -> Unit, modifier: Modifier = Modifier, isEditing: Boolean = false) {
    var draft by remember { mutableStateOf(uiState.config) }
    var previousConfig by remember { mutableStateOf(uiState.config) }
    LaunchedEffect(uiState.config) {
        draft = mergeConnectionDraft(draft, previousConfig, uiState.config)
        previousConfig = uiState.config
    }
    val profile = draft.profile()
    val baseUrl = profile.baseUrl
    val username = profile.username
    val password = profile.password
    var passwordVisible by rememberSaveable { mutableStateOf(false) }
    var authExpanded by rememberSaveable { mutableStateOf(false) }
    val focus = LocalFocusManager.current
    val dirty = draft != uiState.config
    val connected = uiState.lastHealthSummary != null && uiState.errorMessage == null &&
        (uiState.systemRemote || uiState.config.mode == TransportMode.SYSTEM || uiState.networkStatus.ready)
    val loggedInWithoutAddress = draft.mode == TransportMode.TAILSCALE && baseUrl.isBlank() &&
        uiState.config.mode == TransportMode.TAILSCALE && uiState.networkStatus.ready
    Column(modifier.fillMaxSize().windowInsetsPadding(WindowInsets.statusBars)
        .then(if (isEditing) Modifier else Modifier.windowInsetsPadding(WindowInsets.navigationBars)).imePadding()) {
        Column(Modifier.weight(1f).verticalScroll(rememberScrollState()).padding(horizontal = 16.dp, vertical = 16.dp),
            verticalArrangement = Arrangement.spacedBy(14.dp)) {
            Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                Column(Modifier.weight(1f)) {
                    Text("设置", fontSize = 28.sp, fontWeight = FontWeight.Bold)
                    Text("管理连接与更新", style = MaterialTheme.typography.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
                }
                val tint = if (connected) MaterialTheme.colorScheme.tertiary else MaterialTheme.colorScheme.onSurfaceVariant
                Surface(color = tint.copy(alpha = 0.09f), shape = RoundedCornerShape(24.dp)) {
                    Row(Modifier.padding(horizontal = 12.dp, vertical = 8.dp), verticalAlignment = Alignment.CenterVertically) {
                        Icon(if (connected) Icons.Rounded.CheckCircle else Icons.Rounded.Info, null, tint = tint, modifier = Modifier.size(16.dp))
                        Spacer(Modifier.width(6.dp))
                        Text(if (connected) "服务已连接" else if (uiState.isConfigured) "等待连接" else "未配置",
                            style = MaterialTheme.typography.labelMedium, fontWeight = FontWeight.SemiBold, color = tint)
                    }
                }
            }
            SettingsSection {
                Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                    Column(Modifier.weight(1f)) {
                        Text("网络自适应", style = MaterialTheme.typography.titleMedium)
                        Text("切换 Wi-Fi 或移动网络时自动重连。连续失败后尝试同一电脑的备用线路，弱网时降低预览流量。",
                            style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                        Text("当前线路 · " + (if (uiState.systemRemote) "Tailscale（系统）" else uiState.config.mode.label) + if (uiState.config.lanBinding.isNotEmpty()) " · 已配对 " + uiState.config.system.serverName else "", color = MaterialTheme.colorScheme.primary)
                        val address = if (uiState.systemRemote) uiState.config.tailscale.baseUrl else uiState.config.baseUrl
                        if (address.isNotBlank()) Text(address, style = MaterialTheme.typography.bodySmall)
                    }
                    Switch(checked = draft.adaptive, onCheckedChange = { draft = draft.copy(adaptive = it) })
                }
            }
            NetworkSettings(uiState, draft, { draft = it }, {
                // Login is independent of an unsubmitted server-address edit.
                onSave(draft.withProfile(draft.profile().copy(baseUrl = uiState.config.tailscale.baseUrl)))
            })
            SettingsSection {
                SettingsSectionHeader(Icons.Rounded.Wifi, "${draft.mode.label} 服务器", "切换网络时自动使用对应地址")
                if (draft.mode != TransportMode.SYSTEM) Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                    Column(Modifier.weight(1f)) {
                        Text("自动适配服务器地址", style = MaterialTheme.typography.titleSmall)
                        Text("连接电脑后自动同步可用地址，关闭后使用手动地址", style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant)
                    }
                    Switch(checked = profile.automaticAddress, onCheckedChange = { draft = draft.withProfile(profile.copy(automaticAddress = it)) })
                }
                Spacer(Modifier.height(14.dp))
                OutlinedTextField(value = baseUrl, onValueChange = { draft = draft.withProfile(profile.copy(baseUrl = it, serverName = "")) }, modifier = Modifier.fillMaxWidth(),
                    label = { Text(if (uiState.systemRemote && draft.mode == TransportMode.SYSTEM) "备用局域网地址" else "服务器地址") }, placeholder = { Text(if (draft.mode == TransportMode.TAILSCALE) "https://电脑名.网络名.ts.net" else "https://192.168.1.10:8000") },
                    leadingIcon = { Icon(Icons.Rounded.Link, null) }, singleLine = true,
                    trailingIcon = { if (baseUrl.isNotBlank()) IconButton(onClick = { draft = draft.withProfile(profile.copy(baseUrl = "")) }) {
                        Icon(Icons.Rounded.Cancel, "清空服务器地址", tint = MaterialTheme.colorScheme.onSurfaceVariant)
                    } },
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Uri), shape = RoundedCornerShape(12.dp))
                Spacer(Modifier.height(10.dp))
                SettingsDisclosure(Icons.Rounded.Person, "访问认证",
                    if (username.isNotBlank() || password.isNotBlank()) "已填写认证信息" else "未设置（可选）",
                    authExpanded, { authExpanded = !authExpanded }, outlined = true)
                AnimatedVisibility(authExpanded) {
                    Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                        Text("仅在服务器启用认证时填写", style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
                        OutlinedTextField(value = username, onValueChange = { draft = draft.withProfile(profile.copy(username = it)) }, label = { Text("用户名（可选）") },
                            singleLine = true, leadingIcon = { Icon(Icons.Rounded.Person, null) },
                            shape = RoundedCornerShape(12.dp), modifier = Modifier.fillMaxWidth())
                        OutlinedTextField(value = password, onValueChange = { draft = draft.withProfile(profile.copy(password = it)) }, label = { Text("密码（可选）") }, singleLine = true,
                            leadingIcon = { Icon(Icons.Rounded.Lock, null) },
                            trailingIcon = { IconButton(onClick = { passwordVisible = !passwordVisible }) {
                                Icon(if (passwordVisible) Icons.Rounded.VisibilityOff else Icons.Rounded.Visibility,
                                    if (passwordVisible) "隐藏密码" else "显示密码")
                            } }, keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Password),
                            visualTransformation = if (passwordVisible) VisualTransformation.None else PasswordVisualTransformation(),
                            shape = RoundedCornerShape(12.dp), modifier = Modifier.fillMaxWidth())
                    }
                }
            }

            UpdateSettings(uiState, onCheckUpdate, onInstallUpdate)
            uiState.errorMessage?.let { message ->
                Surface(color = MaterialTheme.colorScheme.errorContainer, shape = RoundedCornerShape(12.dp)) {
                    Text(message, Modifier.fillMaxWidth().padding(14.dp), color = MaterialTheme.colorScheme.onErrorContainer,
                        style = MaterialTheme.typography.bodyMedium)
                }
            }
        }
        Surface(color = MaterialTheme.colorScheme.background) {
            Column(Modifier.fillMaxWidth().padding(horizontal = 16.dp).padding(top = 6.dp, bottom = 10.dp)) {
                if (dirty && uiState.isConfigured) Text("有未保存的更改", style = MaterialTheme.typography.labelMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant, modifier = Modifier.padding(bottom = 6.dp))
                Button(onClick = {
                    focus.clearFocus()
                    val url = baseUrl.trim().let { if (it.isNotEmpty() && !it.startsWith("https://")) "https://$it" else it }
                    onSave(draft.withProfile(profile.copy(baseUrl = url)))
                }, enabled = !uiState.isChecking && !loggedInWithoutAddress && (baseUrl.isNotBlank() || draft.mode == TransportMode.TAILSCALE), modifier = Modifier.fillMaxWidth().height(48.dp),
                    shape = RoundedCornerShape(12.dp)) {
                    if (uiState.isChecking) {
                        CircularProgressIndicator(Modifier.size(18.dp), strokeWidth = 2.dp, color = MaterialTheme.colorScheme.onPrimary)
                        Spacer(Modifier.width(8.dp))
                    }
                    Text(if (uiState.isChecking) "连接中…" else if (loggedInWithoutAddress) "已登录，请填写地址" else if (baseUrl.isBlank() && draft.mode == TransportMode.TAILSCALE) "启动 Tailscale 登录" else if (isEditing) "保存设置" else "保存并连接",
                        style = MaterialTheme.typography.titleMedium, fontWeight = FontWeight.SemiBold)
                }
            }
        }
    }
}

@Composable
internal fun SettingsSection(content: @Composable ColumnScope.() -> Unit) {
    Surface(Modifier.fillMaxWidth(), shape = RoundedCornerShape(16.dp), color = MaterialTheme.colorScheme.surface,
        border = BorderStroke(1.dp, MaterialTheme.colorScheme.outline)) {
        Column(Modifier.padding(14.dp), content = content)
    }
}

@Composable
internal fun SettingsSectionHeader(icon: ImageVector, title: String, subtitle: String, action: (@Composable () -> Unit)? = null) {
    Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
        Surface(shape = RoundedCornerShape(24.dp), color = MaterialTheme.colorScheme.primaryContainer) {
            Icon(icon, null, Modifier.padding(10.dp).size(22.dp), tint = MaterialTheme.colorScheme.primary)
        }
        Spacer(Modifier.width(12.dp))
        Column(Modifier.weight(1f)) {
            Text(title, style = MaterialTheme.typography.titleMedium, fontWeight = FontWeight.Bold)
            Text(subtitle, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
        action?.invoke()
    }
}

@Composable
internal fun SettingsDisclosure(icon: ImageVector, title: String, subtitle: String, expanded: Boolean, onClick: () -> Unit,
    outlined: Boolean = false) {
    Surface(Modifier.fillMaxWidth().clickable(role = Role.Button, onClickLabel = if (expanded) "收起$title" else "展开$title", onClick = onClick),
        shape = RoundedCornerShape(12.dp), color = MaterialTheme.colorScheme.surface,
        border = if (outlined) BorderStroke(1.dp, MaterialTheme.colorScheme.outline) else null) {
        Row(Modifier.padding(vertical = 12.dp, horizontal = if (outlined) 10.dp else 4.dp), verticalAlignment = Alignment.CenterVertically) {
            Icon(icon, null, Modifier.size(22.dp), tint = MaterialTheme.colorScheme.onSurfaceVariant)
            Spacer(Modifier.width(12.dp))
            Column(Modifier.weight(1f)) {
                Text(title, style = MaterialTheme.typography.titleSmall, fontWeight = FontWeight.SemiBold)
                Text(subtitle, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
            }
            Icon(if (expanded) Icons.Rounded.ExpandLess else Icons.Rounded.ExpandMore, null, tint = MaterialTheme.colorScheme.onSurfaceVariant)
        }
    }
}
