<template>
    <div class="screen_app" :class="{
        is_fullscreen: isFullscreenView,
        rotate_landscape: rotateActive,
        mobile_screen: compactMode && !isFullscreenView,
        keyboard_open: keyboardOpen,
        read_only: wsState.readOnly
    }" :style="rotateStyle">
        <PageHeader v-if="!isFullscreenView" title="屏幕控制"
            :subtitle="statusSummary"
            :hide-tools="wsState.readOnly"
            @open-tool="openTool" />

        <div v-if="isFullscreenView" class="fs_toolbar"
            :class="{ is_collapsed: fsToolbarHidden, is_readonly: wsState.readOnly }"
            role="toolbar" aria-label="全屏控制">
            <div v-if="!fsToolbarHidden" class="fs_toolbar_row">
                <button type="button" class="fs_tool_btn" :class="{ is_active: paused }"
                    :title="paused ? '继续画面' : '暂停画面'"
                    :aria-label="paused ? '继续画面' : '暂停画面'" @click="togglePause">
                    <svg v-if="paused" viewBox="0 0 24 24" width="17" height="17"
                        fill="currentColor" aria-hidden="true">
                        <path d="M8 5.2v13.6L19 12z" />
                    </svg>
                    <svg v-else viewBox="0 0 24 24" width="17" height="17" fill="none"
                        stroke="currentColor" stroke-width="2.4" stroke-linecap="round"
                        aria-hidden="true">
                        <path d="M9 6v12M15 6v12" />
                    </svg>
                </button>
                <template v-if="!wsState.readOnly">
                <button type="button" class="fs_tool_btn" title="命令行" aria-label="命令行"
                    @click="openTool('cmd')">
                    <svg viewBox="0 0 24 24" width="18" height="18" fill="none"
                        stroke="currentColor" stroke-width="1.9" stroke-linecap="round"
                        stroke-linejoin="round" aria-hidden="true">
                        <rect x="3" y="4.5" width="18" height="15" rx="2.4" />
                        <path d="m7 9.5 3 2.5-3 2.5M12.5 14.5h4" />
                    </svg>
                </button>
                <button type="button" class="fs_tool_btn" title="进程管理" aria-label="进程管理"
                    @click="openTool('processes')">
                    <svg viewBox="0 0 24 24" width="18" height="18" fill="none"
                        stroke="currentColor" stroke-width="1.8" stroke-linecap="round"
                        stroke-linejoin="round" aria-hidden="true">
                        <rect x="6" y="6" width="12" height="12" rx="2.4" />
                        <rect x="9.5" y="9.5" width="5" height="5" rx="1.2" />
                        <path d="M9 3v3M15 3v3M9 18v3M15 18v3M3 9h3M3 15h3M18 9h3M18 15h3" />
                    </svg>
                </button>
                <button type="button" class="fs_tool_btn" :class="{ is_active: textOpen }"
                    title="文本输入" aria-label="文本输入" :aria-pressed="textOpen"
                    @click="toggleTextBar">
                    <svg viewBox="0 0 24 24" width="17" height="17" fill="none"
                        stroke="currentColor" stroke-width="1.9" stroke-linecap="round"
                        stroke-linejoin="round" aria-hidden="true">
                        <rect x="3" y="5" width="18" height="14" rx="2.4" />
                        <path d="M8 9.5h8M12 9.5v6" />
                    </svg>
                </button>
                <button type="button" class="fs_tool_btn" :class="{ is_active: keyboardOpen }"
                    :title="keyboardOpen ? '收起虚拟键盘' : '打开虚拟键盘'"
                    :aria-label="keyboardOpen ? '收起虚拟键盘' : '打开虚拟键盘'"
                    :aria-pressed="keyboardOpen" @click="toggleKeyboard">
                    <svg viewBox="0 0 24 24" width="18" height="18" fill="none"
                        stroke="currentColor" stroke-width="1.9" stroke-linecap="round"
                        stroke-linejoin="round" aria-hidden="true">
                        <rect x="3" y="6" width="18" height="12" rx="2.4" />
                        <path d="M7 10h.01M11 10h.01M15 10h.01M18 10h.01M7 14h10" />
                    </svg>
                </button>
                </template>
                <button type="button" class="fs_tool_btn" title="设置" aria-label="设置"
                    @click="fsPanel = 'settings'">
                    <svg viewBox="0 0 24 24" width="17" height="17" fill="none"
                        stroke="currentColor" stroke-width="1.7" stroke-linecap="round"
                        stroke-linejoin="round" aria-hidden="true">
                        <path d="M12.22 2h-.44a2 2 0 0 0-2 2v.18a2 2 0 0 1-1 1.73l-.43.25a2 2 0 0 1-2 0l-.15-.08a2 2 0 0 0-2.73.73l-.22.38a2 2 0 0 0 .73 2.73l.15.1a2 2 0 0 1 1 1.72v.51a2 2 0 0 1-1 1.74l-.15.09a2 2 0 0 0-.73 2.73l.22.38a2 2 0 0 0 2.73.73l.15-.08a2 2 0 0 1 2 0l.43.25a2 2 0 0 1 1 1.73V20a2 2 0 0 0 2 2h.44a2 2 0 0 0 2-2v-.18a2 2 0 0 1 1-1.73l.43-.25a2 2 0 0 1 2 0l.15.08a2 2 0 0 0 2.73-.73l.22-.38a2 2 0 0 0-.73-2.73l-.15-.09a2 2 0 0 1-1-1.74v-.51a2 2 0 0 1 1-1.72l.15-.1a2 2 0 0 0 .73-2.73l-.22-.38a2 2 0 0 0-2.73-.73l-.15.08a2 2 0 0 1-2 0l-.43-.25a2 2 0 0 1-1-1.73V4a2 2 0 0 0-2-2z" />
                        <circle cx="12" cy="12" r="3.1" />
                    </svg>
                </button>
                <button type="button" class="fs_tool_btn" title="旋转显示方向"
                    aria-label="旋转显示方向" @click="toggleRotate">
                    <svg viewBox="0 0 24 24" width="18" height="18" fill="none"
                        stroke="currentColor" stroke-width="1.8" stroke-linecap="round"
                        stroke-linejoin="round" aria-hidden="true">
                        <rect x="3.5" y="3.5" width="10.5" height="14" rx="2.2" />
                        <rect x="9.5" y="10.5" width="11" height="10" rx="2.2" />
                    </svg>
                </button>
                <button type="button" class="fs_tool_btn" :class="{ is_active: wsState.readOnly }"
                    :title="wsState.readOnly ? '退出只读采集' : '开启只读采集'"
                    :aria-label="wsState.readOnly ? '退出只读采集' : '开启只读采集'"
                    :aria-pressed="wsState.readOnly" :disabled="readOnlyBusy" @click="toggleReadOnly">
                    <svg viewBox="0 0 24 24" width="18" height="18" fill="none"
                        stroke="currentColor" stroke-width="1.9" stroke-linecap="round"
                        stroke-linejoin="round" aria-hidden="true">
                        <path d="M2.5 12s3.5-6 9.5-6 9.5 6 9.5 6-3.5 6-9.5 6-9.5-6-9.5-6z" />
                        <circle cx="12" cy="12" r="2.8" />
                    </svg>
                </button>
                <button type="button" class="fs_tool_btn is_primary" title="退出全屏"
                    aria-label="退出全屏" @click="exitFullscreenView">
                    <svg viewBox="0 0 24 24" width="17" height="17" fill="none"
                        stroke="currentColor" stroke-width="2.1" stroke-linecap="round"
                        stroke-linejoin="round" aria-hidden="true">
                        <path d="M9 4v5H4M15 4v5h5M20 15h-5v5M4 15h5v5" />
                    </svg>
                </button>
                <button type="button" class="fs_tool_btn" title="收起控制栏"
                    aria-label="收起控制栏" @click="fsToolbarHidden = true">
                    <svg viewBox="0 0 24 24" width="16" height="16" fill="none"
                        stroke="currentColor" stroke-width="2.2" stroke-linecap="round"
                        stroke-linejoin="round" aria-hidden="true">
                        <path d="m6 15 6-6 6 6" />
                    </svg>
                </button>
            </div>
            <button v-else type="button" class="fs_tool_btn fs_toolbar_reveal_btn"
                title="展开控制栏" aria-label="展开控制栏" @click="fsToolbarHidden = false">
                <svg viewBox="0 0 24 24" width="17" height="17" fill="none"
                    stroke="currentColor" stroke-width="2.2" stroke-linecap="round"
                    stroke-linejoin="round" aria-hidden="true">
                    <path d="m6 9 6 6 6-6" />
                </svg>
            </button>
        </div>

        <main class="screen_main">
            <aside v-if="!isFullscreenView && !compactMode" class="screen_sidebar">
                <div class="side_panel">
                    <h2 class="panel_title">功能</h2>
                    <div class="quick_panel">
                        <template v-if="!wsState.readOnly">
                        <button type="button" class="quick_btn is_primary" @click="toggleKeyboard">
                            <span class="quick_icon">⌨</span>
                            <span>虚拟键盘</span>
                        </button>
                        <button type="button" class="quick_btn" @click="openTool('cmd')">
                            <span class="quick_icon">&gt;_</span>
                            <span>命令行</span>
                        </button>
                        <button type="button" class="quick_btn" @click="openTool('processes')">
                            <span class="quick_icon">▤</span>
                            <span>进程管理</span>
                        </button>
                        <button type="button" class="quick_btn" :class="{ is_active: textOpen }"
                            @click="toggleTextBar">
                            <span class="quick_icon">T</span>
                            <span>文字输入</span>
                        </button>
                        </template>
                        <button type="button" class="quick_btn quick_btn_readonly"
                            :class="{ is_active: wsState.readOnly }" :disabled="readOnlyBusy"
                            @click="toggleReadOnly">
                            <span class="quick_icon">◉</span>
                            <span>{{ wsState.readOnly ? '退出只读采集' : '只读采集模式' }}</span>
                        </button>
                    </div>
                </div>

                <div class="side_panel">
                    <h2 class="panel_title">画面设置</h2>
                    <div class="setting_line">
                        <span>画质档位</span>
                        <WaSelect :model-value="qualityKey" :options="qualityOptions"
                            aria-label="画质档位" @change="setQuality" />
                    </div>
                    <div class="setting_line">
                        <span>捕获显示器</span>
                        <WaSelect :model-value="currentMonitor" :options="monitorOptions"
                            :disabled="monitors.length <= 1 || monitorBusy || wsState.readOnly"
                            aria-label="捕获显示器" @change="onMonitorSelect" />
                    </div>
                    <div class="setting_line">
                        <span>触屏方式</span>
                        <div class="segmented">
                            <button type="button" :class="{ is_active: !directTouch }"
                                @click="setTouchMode(false)">触控板</button>
                            <button type="button" :class="{ is_active: directTouch }"
                                @click="setTouchMode(true)">直接触控</button>
                        </div>
                    </div>
                    <div class="setting_line">
                        <span>状态浮窗</span>
                        <button type="button" class="mini_switch" :class="{ is_on: showHud }"
                            :aria-pressed="showHud" @click="toggleHud">
                            <i></i>
                        </button>
                    </div>
                    <p v-if="monitorError" class="setting_error">{{ monitorError }}</p>
                </div>

                <div class="side_panel info_panel">
                    <div class="info_row"><span>画质 / 编码</span><strong>{{ activeConfig.label }} · {{ codecLabel }}</strong></div>
                    <div class="info_row"><span>分辨率</span><strong>{{ stats.width || '—' }} × {{ stats.height || '—' }}</strong></div>
                    <div class="info_row"><span>接收 / 显示</span><strong>{{ stats.inFps }} / {{ stats.outFps }} fps</strong></div>
                    <div class="info_row"><span>延迟</span><strong>{{ wsState.latency == null ? '—' : `${wsState.latency} ms` }}</strong></div>
                </div>
            </aside>

            <section class="screen_stage_panel">
                <div v-if="showHud && compactMode && !isFullscreenView" class="mobile_status_strip">
                    <span class="hud_chip" :class="{ is_on: wsState.connected && !paused }">
                        <i></i>{{ hudStatus }}
                    </span>
                    <span class="hud_chip">{{ activeConfig.label }}</span>
                    <span class="hud_chip">{{ codecLabel }}</span>
                    <span v-if="stats.width" class="hud_chip">{{ stats.width }}×{{ stats.height }}</span>
                    <span class="hud_chip">{{ stats.outFps }} fps</span>
                    <span v-if="wsState.latency != null" class="hud_chip">{{ wsState.latency }} ms</span>
                </div>
                <div class="stage_shell">
                    <div ref="stageRef" class="stage" :style="{ '--stage_aspect': stageAspect }">
                        <canvas ref="canvasRef" class="stage_canvas" @pointerdown="handlePointerDown"
                            @pointermove="handlePointerMove" @pointerup="handlePointerUp"
                            @pointercancel="handlePointerCancel" @pointerleave="handlePointerLeave"
                            @wheel="handleWheel" @contextmenu.prevent></canvas>

                        <div v-show="cursorDot.visible && !wsState.readOnly" class="cursor_dot"
                            :style="{ left: `${cursorDot.x}px`, top: `${cursorDot.y}px` }"></div>

                        <div v-if="showHint || !wsState.connected" class="stage_hint">
                            <span v-if="!wsState.connected">正在连接控制服务…</span>
                            <span v-else>{{ hint }}</span>
                        </div>

                        <div v-if="showHud && (isFullscreenView || !compactMode)" class="stage_hud">
                            <span class="hud_chip" :class="{ is_on: wsState.connected && !paused }">
                                <i></i>{{ hudStatus }}
                            </span>
                            <span class="hud_chip">{{ activeConfig.label }}</span>
                            <span class="hud_chip">{{ codecLabel }}</span>
                            <span v-if="stats.width" class="hud_chip">{{ stats.width }}×{{ stats.height }}</span>
                            <span class="hud_chip">{{ stats.outFps }} fps</span>
                            <span v-if="wsState.latency != null" class="hud_chip">{{ wsState.latency }} ms</span>
                        </div>

                        <div v-if="!textOpen && !wsState.readOnly && wsState.localDetected && wsState.local && !wsState.localInputEnabled"
                            class="stage_banner" role="status">
                            <span>本机预览：触控已暂停，避免光标回环</span>
                            <button type="button" @click="setLocalInputEnabled(true)">启用本机控制</button>
                        </div>
                        <div v-if="!textOpen && !wsState.readOnly && wsState.localDetected && wsState.local && wsState.localInputEnabled && !isFullscreenView"
                            class="stage_banner is_ok">
                            <span>本机预览：输入已启用</span>
                            <button type="button" @click="setLocalInputEnabled(false)">暂停输入</button>
                        </div>

                        <div v-if="textOpen && !wsState.readOnly" class="stage_textbar">
                            <WaInput v-model="textValue" class="stage_textinput"
                                placeholder="输入要发送到被控电脑的文字，回车发送"
                                enterkeyhint="send" aria-label="发送文字"
                                @keydown.stop="onTextKeydown" />
                            <button type="button" class="bar_btn is_primary" @click="sendTextMessage">发送</button>
                            <button type="button" class="bar_btn" @click="toggleTextBar">关闭</button>
                        </div>

                        <button v-if="!isFullscreenView && !compactMode" type="button" class="stage_fullscreen_btn"
                            @click="enterFullscreenView">全屏</button>
                    </div>
                </div>
            </section>
        </main>

        <section v-if="compactMode && !isFullscreenView" class="mobile_bottom">
            <nav class="mobile_actions" aria-label="屏幕控制操作">
                <button type="button" class="mobile_action_btn" :class="{ is_active: paused }"
                    :title="paused ? '继续画面' : '暂停画面'"
                    :aria-pressed="paused" @click="togglePause">
                    <svg v-if="paused" viewBox="0 0 24 24" width="15" height="15" fill="currentColor"
                        aria-hidden="true">
                        <path d="M8 5.2v13.6L19 12z" />
                    </svg>
                    <svg v-else viewBox="0 0 24 24" width="15" height="15" fill="none"
                        stroke="currentColor" stroke-width="2.4" stroke-linecap="round"
                        aria-hidden="true">
                        <path d="M9 6v12M15 6v12" />
                    </svg>
                    <span>{{ paused ? '继续' : '暂停' }}</span>
                </button>
                <template v-if="!wsState.readOnly">
                <button type="button" class="mobile_action_btn" title="命令行" @click="openTool('cmd')">
                    <svg viewBox="0 0 24 24" width="15" height="15" fill="none"
                        stroke="currentColor" stroke-width="1.9" stroke-linecap="round"
                        stroke-linejoin="round" aria-hidden="true">
                        <rect x="3" y="4.5" width="18" height="15" rx="2.4" />
                        <path d="m7 9.5 3 2.5-3 2.5M12.5 14.5h4" />
                    </svg>
                    <span>命令行</span>
                </button>
                <button type="button" class="mobile_action_btn" title="进程管理"
                    @click="openTool('processes')">
                    <svg viewBox="0 0 24 24" width="15" height="15" fill="none"
                        stroke="currentColor" stroke-width="1.8" stroke-linecap="round"
                        stroke-linejoin="round" aria-hidden="true">
                        <rect x="6" y="6" width="12" height="12" rx="2.4" />
                        <rect x="9.5" y="9.5" width="5" height="5" rx="1.2" />
                        <path d="M9 3v3M15 3v3M9 18v3M15 18v3M3 9h3M3 15h3M18 9h3M18 15h3" />
                    </svg>
                    <span>进程</span>
                </button>
                <button type="button" class="mobile_action_btn" :class="{ is_active: textOpen }"
                    title="文本输入" :aria-pressed="textOpen" @click="toggleTextBar">
                    <svg viewBox="0 0 24 24" width="15" height="15" fill="none"
                        stroke="currentColor" stroke-width="1.9" stroke-linecap="round"
                        stroke-linejoin="round" aria-hidden="true">
                        <rect x="3" y="5" width="18" height="14" rx="2.4" />
                        <path d="M8 9.5h8M12 9.5v6" />
                    </svg>
                    <span>文本输入</span>
                </button>
                </template>
                <button type="button" class="mobile_action_btn"
                    :class="{ is_active: wsState.readOnly }"
                    :title="wsState.readOnly ? '退出只读采集' : '只读采集模式'"
                    :aria-pressed="wsState.readOnly" :disabled="readOnlyBusy" @click="toggleReadOnly">
                    <svg viewBox="0 0 24 24" width="15" height="15" fill="none"
                        stroke="currentColor" stroke-width="1.8" stroke-linecap="round"
                        stroke-linejoin="round" aria-hidden="true">
                        <path d="M2.5 12s3.5-6 9.5-6 9.5 6 9.5 6-3.5 6-9.5 6-9.5-6-9.5-6z" />
                        <circle cx="12" cy="12" r="2.8" />
                    </svg>
                    <span>{{ wsState.readOnly ? '只读中' : '只读' }}</span>
                </button>
                <button type="button" class="mobile_action_btn"
                    :class="{ is_active: fsPanel === 'settings' }" title="设置"
                    :aria-expanded="fsPanel === 'settings'" @click="fsPanel = 'settings'">
                    <svg viewBox="0 0 24 24" width="15" height="15" fill="none"
                        stroke="currentColor" stroke-width="1.6" stroke-linecap="round"
                        stroke-linejoin="round" aria-hidden="true">
                        <path d="M12.22 2h-.44a2 2 0 0 0-2 2v.18a2 2 0 0 1-1 1.73l-.43.25a2 2 0 0 1-2 0l-.15-.08a2 2 0 0 0-2.73.73l-.22.38a2 2 0 0 0 .73 2.73l.15.1a2 2 0 0 1 1 1.72v.51a2 2 0 0 1-1 1.74l-.15.09a2 2 0 0 0-.73 2.73l.22.38a2 2 0 0 0 2.73.73l.15-.08a2 2 0 0 1 2 0l.43.25a2 2 0 0 1 1 1.73V20a2 2 0 0 0 2 2h.44a2 2 0 0 0 2-2v-.18a2 2 0 0 1 1-1.73l.43-.25a2 2 0 0 1 2 0l.15.08a2 2 0 0 0 2.73-.73l.22-.38a2 2 0 0 0-.73-2.73l-.15-.09a2 2 0 0 1-1-1.74v-.51a2 2 0 0 1 1-1.72l.15-.1a2 2 0 0 0 .73-2.73l-.22-.38a2 2 0 0 0-2.73-.73l-.15.08a2 2 0 0 1-2 0l-.43-.25a2 2 0 0 1-1-1.73V4a2 2 0 0 0-2-2z" />
                        <circle cx="12" cy="12" r="3.1" />
                    </svg>
                    <span>设置</span>
                </button>
                <button type="button" class="mobile_action_btn is_primary" title="全屏"
                    @click="enterFullscreenView">
                    <svg viewBox="0 0 24 24" width="15" height="15" fill="none"
                        stroke="currentColor" stroke-width="2.1" stroke-linecap="round"
                        stroke-linejoin="round" aria-hidden="true">
                        <path d="M8.5 4H4v4.5M15.5 4H20v4.5M20 15.5V20h-4.5M4 15.5V20h4.5" />
                    </svg>
                    <span>全屏</span>
                </button>
            </nav>
            <div v-if="!wsState.readOnly" class="mobile_keyboard_panel">
                <VirtualKeyboard @open-tool="onKeyboardTool" />
            </div>
        </section>

        <nav v-if="!isFullscreenView && !keyboardOpen && !compactMode" class="mobile_dock">
            <button type="button" @click="togglePause">{{ paused ? '继续' : '暂停' }}</button>
            <button v-if="!wsState.readOnly" type="button" @click="toggleKeyboard">键盘</button>
            <button v-if="!wsState.readOnly" type="button" @click="functionOpen = true">功能</button>
            <button type="button" @click="enterFullscreenView">全屏</button>
            <button type="button" @click="settingsOpen = true">设置</button>
        </nav>

        <section v-if="keyboardOpen && !wsState.readOnly" class="keyboard_sheet"
            :style="keyboardSheetStyle" aria-label="虚拟键盘" @pointerdown="onKeyboardDragStart">
            <span class="vk_drag_handle" aria-hidden="true"></span>
            <span class="vk_resize_handle" aria-hidden="true"
                @pointerdown.stop.prevent="onKeyboardResizeStart"></span>
            <VirtualKeyboard @open-tool="onKeyboardTool" />
        </section>

        <ToolDialog :open="functionOpen" title="功能" width="min(420px, 92vw)" height="auto"
            size="compact" @close="functionOpen = false">
            <div class="function_menu">
                <button type="button" class="func_item" @click="runFunction('cmd')">
                    <span class="func_icon">&gt;_</span>
                    <span class="func_text"><b>命令行</b><small>执行 CMD 命令并查看输出</small></span>
                </button>
                <button type="button" class="func_item" @click="runFunction('processes')">
                    <span class="func_icon">▤</span>
                    <span class="func_text"><b>进程管理</b><small>查看、结束或重启进程</small></span>
                </button>
                <button type="button" class="func_item" @click="runFunction('text')">
                    <span class="func_icon">T</span>
                    <span class="func_text"><b>文字输入</b><small>输入文字并发送到被控电脑</small></span>
                </button>
                <button type="button" class="func_item" @click="runFunction('keyboard')">
                    <span class="func_icon">⌨</span>
                    <span class="func_text"><b>{{ keyboardFuncTitle }}</b><small>{{ keyboardFuncHint }}</small></span>
                </button>
            </div>
        </ToolDialog>

        <ToolDialog :open="settingsOpen" title="显示与触控设置" width="min(520px, 94vw)"
            height="min(480px, 86vh)" size="compact" @close="settingsOpen = false">
            <div class="mobile_settings">
                <div class="setting_line">
                    <span>画质档位</span>
                    <WaSelect :model-value="qualityKey" :options="qualityOptions"
                        aria-label="画质档位" @change="setQuality" />
                </div>
                <div class="setting_line">
                    <span>捕获显示器</span>
                    <WaSelect :model-value="currentMonitor" :options="monitorOptions"
                        :disabled="monitors.length <= 1 || monitorBusy || wsState.readOnly"
                        aria-label="捕获显示器" @change="onMonitorSelect" />
                </div>
                <div class="setting_line">
                    <span>触屏方式</span>
                    <div class="segmented">
                        <button type="button" :class="{ is_active: !directTouch }"
                            @click="setTouchMode(false)">触控板</button>
                        <button type="button" :class="{ is_active: directTouch }"
                            @click="setTouchMode(true)">直接触控</button>
                    </div>
                </div>
                <div class="setting_line">
                    <span>状态浮窗</span>
                    <button type="button" class="mini_switch" :class="{ is_on: showHud }" @click="toggleHud">
                        <i></i>
                    </button>
                </div>
                <div class="setting_line">
                    <span>全屏</span>
                    <button type="button" class="btn btn_line btn_sm" @click="enterFullscreenView">进入全屏</button>
                </div>
                <p v-if="monitorError" class="setting_error">{{ monitorError }}</p>
            </div>
        </ToolDialog>

        <Transition name="fs_drawer_anim">
        <div v-if="fsPanel" class="fs_drawer_overlay" @click.self="fsPanel = null">
            <aside class="fs_drawer" role="dialog" aria-modal="true"
                :aria-label="fsPanel === 'settings' ? '显示与触控设置' : '功能'">
                <header class="fs_drawer_head">
                    <span class="fs_drawer_title">{{ fsPanel === 'settings' ? '显示与触控设置' : '功能' }}</span>
                    <button type="button" class="tool_close" aria-label="关闭" @click="fsPanel = null">
                        <svg viewBox="0 0 24 24" width="18" height="18" fill="none" stroke="currentColor"
                            stroke-width="2" stroke-linecap="round" aria-hidden="true">
                            <path d="M6 6l12 12M18 6 6 18" />
                        </svg>
                    </button>
                </header>
                <div class="fs_drawer_body">
                    <div v-if="fsPanel === 'settings'" class="mobile_settings">
                        <div class="setting_line">
                            <span>画质档位</span>
                            <WaSelect :model-value="qualityKey" :options="qualityOptions"
                                :panel-class="isFullscreenView ? 'is_fs_theme' : ''"
                                aria-label="画质档位" @change="setQuality" />
                        </div>
                        <div class="setting_line">
                            <span>捕获显示器</span>
                            <WaSelect :model-value="currentMonitor" :options="monitorOptions"
                                :panel-class="isFullscreenView ? 'is_fs_theme' : ''"
                                :disabled="monitors.length <= 1 || monitorBusy || wsState.readOnly"
                                aria-label="捕获显示器" @change="onMonitorSelect" />
                        </div>
                        <div class="setting_line">
                            <span>触屏方式</span>
                            <div class="segmented">
                                <button type="button" :class="{ is_active: !directTouch }"
                                    @click="setTouchMode(false)">触控板</button>
                                <button type="button" :class="{ is_active: directTouch }"
                                    @click="setTouchMode(true)">直接触控</button>
                            </div>
                        </div>
                        <div class="setting_line">
                            <span>状态浮窗</span>
                            <button type="button" class="mini_switch" :class="{ is_on: showHud }"
                                :aria-pressed="showHud" @click="toggleHud">
                                <i></i>
                            </button>
                        </div>
                        <div v-if="!isFullscreenView" class="setting_line">
                            <span>主题</span>
                            <ThemeSwitcher />
                        </div>
                        <div v-if="!isFullscreenView" class="setting_line">
                            <span>画面</span>
                            <button type="button" class="btn btn_line btn_sm" @click="togglePause">
                                {{ paused ? '继续画面' : '暂停画面' }}
                            </button>
                        </div>
                        <div v-if="!isFullscreenView" class="setting_line">
                            <span>全屏</span>
                            <button type="button" class="btn btn_line btn_sm"
                                @click="enterFullscreenView">进入全屏</button>
                        </div>
                        <p v-if="monitorError" class="setting_error">{{ monitorError }}</p>
                    </div>
                    <div v-else class="function_menu">
                        <button type="button" class="func_item" @click="runFunction('cmd')">
                            <span class="func_icon">&gt;_</span>
                            <span class="func_text"><b>命令行</b><small>执行 CMD 命令并查看输出</small></span>
                        </button>
                        <button type="button" class="func_item" @click="runFunction('processes')">
                            <span class="func_icon">▤</span>
                            <span class="func_text"><b>进程管理</b><small>查看、结束或重启进程</small></span>
                        </button>
                        <button type="button" class="func_item" @click="runFunction('text')">
                            <span class="func_icon">T</span>
                            <span class="func_text"><b>文字输入</b><small>输入文字并发送到被控电脑</small></span>
                        </button>
                        <button type="button" class="func_item" @click="runFunction('keyboard')">
                            <span class="func_icon">⌨</span>
                            <span class="func_text"><b>{{ keyboardFuncTitle }}</b><small>{{ keyboardFuncHint }}</small></span>
                        </button>
                    </div>
                </div>
            </aside>
        </div>
        </Transition>

        <ToolDialog :open="toolDialog === 'cmd'" title="命令行" headless @close="toolDialog = null">
            <CmdPanel :link-title="!isFullscreenView" />
        </ToolDialog>

        <ToolDialog :open="toolDialog === 'processes'" title="进程管理" headless
            @close="toolDialog = null">
            <ProcessPanel :link-title="!isFullscreenView" />
        </ToolDialog>
    </div>
</template>

<script setup>
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { useRoute, useRouter } from 'vue-router'
import PageHeader from '@/components/PageHeader.vue'
import ThemeSwitcher from '@/components/ThemeSwitcher.vue'
import ToolDialog from '@/components/ToolDialog.vue'
import WaInput from '@/components/WaInput.vue'
import WaSelect from '@/components/WaSelect.vue'
import VirtualKeyboard from '@/components/VirtualKeyboard.vue'
import CmdPanel from '@/components/CmdPanel.vue'
import ProcessPanel from '@/components/ProcessPanel.vue'
import { QUALITY_PRESETS, useScreenVideo } from '@/core/screenVideo.js'
import { useScreenInput } from '@/core/screenInput.js'
import { ScanMap } from '@/core/keyboardLayout.js'
import { useFloatingKeyboard } from '@/core/useFloatingKeyboard.js'
import {
    inputAllowed,
    onSocketOpen,
    releaseAllInput,
    sendInput,
    setLocalInputEnabled,
    setReadOnly,
    wsState
} from '@/core/ws.js'

const route = useRoute()
const router = useRouter()

const canvasRef = ref(null)
const stageRef = ref(null)
const settingsOpen = ref(false)
const functionOpen = ref(false)
const fsPanel = ref(null)
const fsToolbarHidden = ref(false)
const keyboardOpen = ref(false)
const toolDialog = ref(null)
const textOpen = ref(false)
const textValue = ref('')
const showHud = ref(true)
const monitorError = ref('')
const readOnlyBusy = ref(false)

// 全屏与横屏兜底（微信内置浏览器不支持全屏旋转时使用 CSS 旋转）
const nativeFullscreen = ref(false)
const pseudoFullscreen = ref(false)
const rotateOverride = ref(null)
const viewportSize = ref({ w: window.innerWidth, h: window.innerHeight })
const viewportPortrait = ref(window.innerHeight > window.innerWidth)
const isTouchDevice = window.matchMedia?.('(pointer: coarse)').matches ||
    (navigator.maxTouchPoints || 0) > 0
const isCompactDevice = isTouchDevice && Math.min(window.innerWidth, window.innerHeight) <= 900
const compactMode = computed(() => isCompactDevice)

const isFullscreenView = computed(() => nativeFullscreen.value || pseudoFullscreen.value)
const rotateActive = computed(() => {
    if (!isFullscreenView.value) return false
    if (rotateOverride.value !== null) return rotateOverride.value
    return isCompactDevice && viewportPortrait.value
})

const rotateStyle = computed(() => {
    if (!rotateActive.value) return undefined
    return {
        width: `${viewportSize.value.h}px`,
        height: `${viewportSize.value.w}px`
    }
})

watch(isFullscreenView, value => {
    if (value) return
    fsPanel.value = null
    keyboardOpen.value = false
    fsToolbarHidden.value = false
})

const { keyboardSheetStyle, onKeyboardDragStart, onKeyboardResizeStart, resetKeyboardPosition } =
    useFloatingKeyboard({
        keyboardOpen,
        isFullscreenView,
        rotateActive,
        viewportSize
    })

const {
    qualityKey,
    paused,
    codecLabel,
    hint,
    showHint,
    monitors,
    currentMonitor,
    monitorBusy,
    stats,
    activeConfig,
    togglePause: toggleVideoPause,
    setQuality,
    switchMonitor
} = useScreenVideo(canvasRef)

const {
    directTouch,
    cursorDot,
    handlePointerDown,
    handlePointerMove,
    handlePointerEnd,
    handlePointerLeave,
    handleWheel,
    toggleTouchMode,
    clearInput
} = useScreenInput(canvasRef, stageRef, { isRotated: () => rotateActive.value })

let fullscreenTimer = null
let monitorErrorTimer = null
let pendingOpenTool = null
let offOpen = null
const remoteKeys = new Set()

const statusSummary = computed(() => {
    if (!wsState.connected) return '正在连接控制服务…'
    if (wsState.readOnly) return '只读采集模式 · 仅查看共享画面'
    if (paused.value) return '画面已暂停'
    return `${activeConfig.value.label} · ${codecLabel.value} · ${stats.outFps} fps`
})

const hudStatus = computed(() => {
    if (!wsState.connected) return '连接中'
    if (paused.value) return '已暂停'
    return '实时画面'
})

const stageAspect = computed(() => {
    if (stats.width && stats.height) return `${stats.width} / ${stats.height}`
    return '16 / 9'
})

const qualityOptions = computed(() => {
    return Object.entries(QUALITY_PRESETS).map(([key, preset]) => ({
        value: key,
        label: preset.label
    }))
})

const monitorOptions = computed(() => {
    if (!monitors.value.length) {
        return [{ value: currentMonitor.value, label: '主显示器' }]
    }
    return monitors.value.map(monitor => ({
        value: monitor.index,
        label: `显示器 ${monitor.index} · ${monitor.width}×${monitor.height}${monitor.primary ? ' 主屏' : ''}`
    }))
})

const keyboardFuncTitle = computed(() => {
    return compactMode.value && !isFullscreenView.value ? '键盘页面' : '虚拟键盘'
})

const keyboardFuncHint = computed(() => {
    return compactMode.value && !isFullscreenView.value
        ? '进入独立键盘页面'
        : '打开悬浮虚拟键盘'
})

/**
 * 切换只读采集模式
 */
async function toggleReadOnly() {
    if (readOnlyBusy.value) return
    readOnlyBusy.value = true
    try {
        const result = await setReadOnly(!wsState.readOnly)
        if (typeof result.readOnly === 'boolean') wsState.readOnly = result.readOnly
    } catch (err) {
        monitorError.value = err.message || '切换只读模式失败'
    } finally {
        readOnlyBusy.value = false
    }
}

watch(() => wsState.readOnly, value => {
    if (!value) return
    keyboardOpen.value = false
    textOpen.value = false
    toolDialog.value = null
    fsPanel.value = null
    functionOpen.value = false
})

/**
 * 切换暂停状态
 */
function togglePause() {
    toggleVideoPause()
}

/**
 * 切换捕获显示器
 * @param {number} index 显示器序号
 */
async function onMonitorSelect(index) {
    if (!index || index === currentMonitor.value) return
    const result = await switchMonitor(index)
    if (result.ok) return
    monitorError.value = result.error || '切换显示器失败'
    if (monitorErrorTimer) window.clearTimeout(monitorErrorTimer)
    monitorErrorTimer = window.setTimeout(() => {
        monitorError.value = ''
    }, 3200)
}

/**
 * 切换触屏模式
 * @param {boolean} direct 是否直接触控
 */
function setTouchMode(direct) {
    if (directTouch.value === direct) return
    toggleTouchMode()
}

/**
 * 切换 HUD 显示
 */
function toggleHud() {
    showHud.value = !showHud.value
    try {
        localStorage.setItem('rc_show_hud', showHud.value ? '1' : '0')
    } catch {
        // 忽略隐私模式下的存储限制
    }
}

/**
 * 切换虚拟键盘面板
 */
function toggleKeyboard() {
    if (wsState.readOnly) return
    keyboardOpen.value = !keyboardOpen.value
}

/**
 * 切换文字输入栏
 */
function toggleTextBar() {
    if (wsState.readOnly) return
    textOpen.value = !textOpen.value
    if (textOpen.value) {
        nextTick(() => {
            const input = document.querySelector('.stage_textinput input')
            input?.focus()
        })
    }
}

/**
 * 文字输入框回车发送
 * @param {KeyboardEvent} event 键盘事件
 */
function onTextKeydown(event) {
    if (event.key === 'Enter') {
        event.preventDefault()
        sendTextMessage()
    } else if (event.key === 'Escape') {
        textOpen.value = false
    }
}

/**
 * 发送文字到被控电脑
 */
function sendTextMessage() {
    if (wsState.readOnly) return
    const value = textValue.value
    if (!value) return
    sendInput({ type: 'text', text: value })
    textValue.value = ''
}

/**
 * 打开工具弹框
 * @param {'cmd'|'processes'} tool 工具类型
 */
function openTool(tool) {
    if (wsState.readOnly) return
    toolDialog.value = tool
}

/**
 * 执行功能弹框中的入口
 * @param {'cmd'|'processes'|'text'|'keyboard'} action 功能类型
 */
function runFunction(action) {
    if (wsState.readOnly) return
    functionOpen.value = false
    fsPanel.value = null
    if (action === 'cmd') openTool('cmd')
    else if (action === 'processes') openTool('processes')
    else if (action === 'text') {
        if (!textOpen.value) toggleTextBar()
    } else if (action === 'keyboard') {
        if (compactMode.value && !isFullscreenView.value) router.push('/keyboard')
        else if (!keyboardOpen.value) toggleKeyboard()
    }
}

/**
 * 虚拟键盘内打开工具
 * @param {'cmd'|'processes'} tool 工具类型
 */
function onKeyboardTool(tool) {
    if (wsState.readOnly) return
    keyboardOpen.value = false
    toolDialog.value = tool
}

/**
 * 指针抬起处理
 * @param {PointerEvent} event 指针事件
 */
function handlePointerUp(event) {
    handlePointerEnd(event, false)
}

/**
 * 指针取消处理
 * @param {PointerEvent} event 指针事件
 */
function handlePointerCancel(event) {
    handlePointerEnd(event, true)
}

/**
 * 处理视口尺寸变化
 */
function updateViewportPortrait() {
    viewportSize.value = { w: window.innerWidth, h: window.innerHeight }
    viewportPortrait.value = window.innerHeight > window.innerWidth
    if (!isFullscreenView.value) {
        rotateOverride.value = null
    }
}

/**
 * 全屏状态变化
 */
function onFullscreenChange() {
    const active = Boolean(document.fullscreenElement || document.webkitFullscreenElement)
    nativeFullscreen.value = active
    if (active) {
        pseudoFullscreen.value = false
    } else {
        try {
            navigator.keyboard?.unlock?.()
        } catch {
            // 忽略键盘锁释放异常
        }
    }
    try {
        if (active && viewportPortrait.value && isTouchDevice) {
            screen.orientation?.lock?.('landscape')?.catch?.(() => {})
        }
    } catch {
        // 忽略不支持方向锁定的环境
    }
}

/**
 * 进入全屏（PC 优先锁定 Esc 以便转发到被控端，失败或移动端不支持时使用 CSS 伪全屏）
 */
async function enterFullscreenView() {
    settingsOpen.value = false
    fsPanel.value = null
    keyboardOpen.value = false
    fsToolbarHidden.value = false
    rotateOverride.value = null
    resetKeyboardPosition()
    const element = document.documentElement
    const request = element.requestFullscreen || element.webkitRequestFullscreen
    if (!request) {
        pseudoFullscreen.value = true
        return
    }
    if (!isTouchDevice) {
        const keyboard = navigator.keyboard
        if (!keyboard || typeof keyboard.lock !== 'function') {
            pseudoFullscreen.value = true
            return
        }
        try {
            const result = request.call(element)
            if (result && typeof result.then === 'function') await result
        } catch {
            pseudoFullscreen.value = true
            return
        }
        try {
            await keyboard.lock(['Escape'])
        } catch {
            try {
                const exit = document.exitFullscreen || document.webkitExitFullscreen
                const result = exit?.call(document)
                if (result && typeof result.then === 'function') await result
            } catch {
                // 忽略退出原生全屏异常
            }
            nativeFullscreen.value = false
            pseudoFullscreen.value = true
        }
        return
    }
    try {
        const result = request.call(element)
        if (result && typeof result.then === 'function') await result
    } catch {
        pseudoFullscreen.value = true
        return
    }
    if (fullscreenTimer) window.clearTimeout(fullscreenTimer)
    fullscreenTimer = window.setTimeout(() => {
        fullscreenTimer = null
        if (!nativeFullscreen.value) pseudoFullscreen.value = true
    }, 360)
}

/**
 * 退出全屏
 */
function exitFullscreenView() {
    pseudoFullscreen.value = false
    fsPanel.value = null
    fsToolbarHidden.value = false
    keyboardOpen.value = false
    rotateOverride.value = null
    resetKeyboardPosition()
    try {
        navigator.keyboard?.unlock?.()
    } catch {
        // 忽略键盘锁释放异常
    }
    if (document.fullscreenElement || document.webkitFullscreenElement || nativeFullscreen.value) {
        const exit = document.exitFullscreen || document.webkitExitFullscreen
        try {
            const result = exit?.call(document)
            if (result && typeof result.catch === 'function') result.catch(() => {})
        } catch {
            // 忽略退出全屏异常
        }
    }
    nativeFullscreen.value = false
}

/**
 * 切换全屏横竖方向
 */
function toggleRotate() {
    rotateOverride.value = !rotateActive.value
}

/**
 * 判断是否为输入框目标
 * @param {EventTarget|null} target 事件目标
 * @returns {boolean} 是否为可输入元素
 */
function isTypingTarget(target) {
    if (!target) return false
    const tag = target.tagName
    return tag === 'INPUT' || tag === 'TEXTAREA' || tag === 'SELECT' || target.isContentEditable
}

/**
 * 硬件键盘按下转发
 * @param {KeyboardEvent} event 键盘事件
 */
function onKeyDown(event) {
    if (toolDialog.value || fsPanel.value || isTypingTarget(event.target)) return
    if (!inputAllowed()) return
    const scan = ScanMap[event.code]
    if (!scan || remoteKeys.has(scan)) return
    if (sendInput({ type: 'key', scan, down: true })) {
        remoteKeys.add(scan)
        event.preventDefault()
    }
}

/**
 * 硬件键盘抬起转发
 * @param {KeyboardEvent} event 键盘事件
 */
function onKeyUp(event) {
    if (toolDialog.value || fsPanel.value || isTypingTarget(event.target)) return
    const scan = ScanMap[event.code]
    if (!scan || !remoteKeys.has(scan)) return
    sendInput({ type: 'key', scan, down: false })
    remoteKeys.delete(scan)
    event.preventDefault()
}

/**
 * 释放所有硬件键盘按键
 */
function releaseRemoteKeys() {
    remoteKeys.forEach(scan => {
        sendInput({ type: 'key', scan, down: false })
    })
    remoteKeys.clear()
}

/**
 * 浏览器失焦或页面隐藏时释放输入
 * @param {Event} event 事件
 */
function onVisibilityChange() {
    if (!document.hidden) return
    releaseRemoteKeys()
    clearInput()
}

/**
 * 全局 ESC 仅关闭全屏侧边抽屉，不退出全屏，确保 ESC 可转发给被控端
 * @param {KeyboardEvent} event 键盘事件
 */
function onGlobalKeydown(event) {
    if (event.key !== 'Escape') return
    if (fsPanel.value) {
        fsPanel.value = null
    }
}

onMounted(() => {
    try {
        showHud.value = localStorage.getItem('rc_show_hud') !== '0'
    } catch {
        showHud.value = true
    }
    document.addEventListener('fullscreenchange', onFullscreenChange)
    document.addEventListener('webkitfullscreenchange', onFullscreenChange)
    window.addEventListener('resize', updateViewportPortrait)
    window.addEventListener('orientationchange', updateViewportPortrait)
    window.addEventListener('keydown', onKeyDown)
    window.addEventListener('keyup', onKeyUp)
    window.addEventListener('keydown', onGlobalKeydown)
    window.addEventListener('blur', releaseRemoteKeys)
    window.addEventListener('pagehide', releaseRemoteKeys)
    window.addEventListener('pagehide', clearInput)
    document.addEventListener('visibilitychange', onVisibilityChange)

    const queryTool = String(route.query.tool || '')
    if (queryTool === 'cmd') pendingOpenTool = 'cmd'
    else if (queryTool === 'processes' || queryTool === 'list') pendingOpenTool = 'processes'
    if (pendingOpenTool && wsState.connected) {
        toolDialog.value = pendingOpenTool
        pendingOpenTool = null
    }
    offOpen = onSocketOpen(() => {
        if (pendingOpenTool) {
            toolDialog.value = pendingOpenTool
            pendingOpenTool = null
        }
    })
})

onBeforeUnmount(() => {
    document.removeEventListener('fullscreenchange', onFullscreenChange)
    document.removeEventListener('webkitfullscreenchange', onFullscreenChange)
    window.removeEventListener('resize', updateViewportPortrait)
    window.removeEventListener('orientationchange', updateViewportPortrait)
    window.removeEventListener('keydown', onKeyDown)
    window.removeEventListener('keyup', onKeyUp)
    window.removeEventListener('keydown', onGlobalKeydown)
    window.removeEventListener('blur', releaseRemoteKeys)
    window.removeEventListener('pagehide', releaseRemoteKeys)
    window.removeEventListener('pagehide', clearInput)
    document.removeEventListener('visibilitychange', onVisibilityChange)
    if (fullscreenTimer) window.clearTimeout(fullscreenTimer)
    if (monitorErrorTimer) window.clearTimeout(monitorErrorTimer)
    offOpen?.()
    releaseRemoteKeys()
    releaseAllInput()
    if (nativeFullscreen.value || pseudoFullscreen.value) exitFullscreenView()
})
</script>
