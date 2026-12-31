# Native KDE Frameworks 6 / Qt 6 shell of LumaZine (lumazine-kde).
#
# The egui application keeps building with Cargo alone; this CMake project only builds the KDE
# shell: Cargo compiles the Rust core as the static library lumazine-ffi, CMake links it with
# Qt and KF6. The Qt parts shared with lumaprint-kde (kde/common of LumaPrint) come from the
# LumaPrint source tree Cargo uses: the git checkout, or ../LumaPrint with the local override
# (bin/use-local-lumaprint). Local install: scripts/install-kde-local.sh
cmake_minimum_required(VERSION 3.22)
file(STRINGS "${CMAKE_CURRENT_SOURCE_DIR}/Cargo.toml" LUMAZINE_CARGO_VERSION
     REGEX "^version = \"[0-9]+\\.[0-9]+\\.[0-9]+\"" LIMIT_COUNT 1)
string(REGEX MATCH "[0-9]+\\.[0-9]+\\.[0-9]+" LUMAZINE_CARGO_VERSION "${LUMAZINE_CARGO_VERSION}")
project(lumazine-kde VERSION ${LUMAZINE_CARGO_VERSION}
        DESCRIPTION "LumaZine photo zine studio, native KDE Plasma shell"
        LANGUAGES CXX)
set_property(DIRECTORY APPEND PROPERTY CMAKE_CONFIGURE_DEPENDS "${CMAKE_CURRENT_SOURCE_DIR}/Cargo.toml")

set(CMAKE_CXX_STANDARD 20)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
set(CMAKE_CXX_EXTENSIONS OFF)
set(CMAKE_AUTOMOC ON)
set(CMAKE_AUTORCC ON)
set(CMAKE_EXPORT_COMPILE_COMMANDS ON)

include(GNUInstallDirs)

if(NOT CMAKE_BUILD_TYPE AND NOT CMAKE_CONFIGURATION_TYPES)
    set(CMAKE_BUILD_TYPE RelWithDebInfo CACHE STRING "Build type" FORCE)
    message(STATUS "No CMAKE_BUILD_TYPE given, using ${CMAKE_BUILD_TYPE}")
endif()

option(LUMAZINE_CARGO_OFFLINE "Pass --offline to Cargo" OFF)
set(LUMAPRINT_SOURCE_DIR "" CACHE PATH "LumaPrint source tree (empty: ask cargo metadata)")

find_package(Qt6 6.6 REQUIRED COMPONENTS Core Gui Widgets OpenGL)
find_package(KF6XmlGui 6.0 REQUIRED)
find_package(KF6ConfigWidgets 6.0 REQUIRED)
find_package(KF6ColorScheme 6.0 REQUIRED)
find_package(KF6CoreAddons 6.0 REQUIRED)
find_package(KF6I18n 6.0 REQUIRED)
find_package(KF6WidgetsAddons 6.0 REQUIRED)
find_package(PkgConfig REQUIRED)
find_package(Threads REQUIRED)
pkg_check_modules(LCMS2 REQUIRED IMPORTED_TARGET lcms2)
pkg_check_modules(WAYLAND_CLIENT REQUIRED IMPORTED_TARGET wayland-client)

find_program(CARGO_EXECUTABLE cargo REQUIRED)
set(CARGO_EXTRA_ARGS "")
if(LUMAZINE_CARGO_OFFLINE)
    list(APPEND CARGO_EXTRA_ARGS "--offline")
endif()

# --- LumaPrint source tree: kde/common ---------------------------------------------------
if(NOT LUMAPRINT_SOURCE_DIR)
    # The package lumaprint-ui-kit sits in crates/ui-kit of the LumaPrint tree Cargo resolved.
    execute_process(
        COMMAND "${CARGO_EXECUTABLE}" metadata --format-version 1 ${CARGO_EXTRA_ARGS}
        WORKING_DIRECTORY "${CMAKE_CURRENT_SOURCE_DIR}"
        OUTPUT_VARIABLE LUMAZINE_CARGO_METADATA
        RESULT_VARIABLE LUMAZINE_CARGO_METADATA_RESULT
        ERROR_QUIET)
    if(NOT LUMAZINE_CARGO_METADATA_RESULT EQUAL 0)
        message(FATAL_ERROR "cargo metadata failed; set LUMAPRINT_SOURCE_DIR to a LumaPrint checkout")
    endif()
    string(REGEX MATCH "\"manifest_path\":\"([^\"]*)/crates/ui-kit/Cargo.toml\"" _match "${LUMAZINE_CARGO_METADATA}")
    set(LUMAPRINT_SOURCE_DIR "${CMAKE_MATCH_1}")
endif()
if(NOT EXISTS "${LUMAPRINT_SOURCE_DIR}/kde/common/CMakeLists.txt")
    message(FATAL_ERROR "kde/common not found in the LumaPrint tree '${LUMAPRINT_SOURCE_DIR}'")
endif()
message(STATUS "LumaPrint source tree: ${LUMAPRINT_SOURCE_DIR}")
add_subdirectory("${LUMAPRINT_SOURCE_DIR}/kde/common" "${CMAKE_BINARY_DIR}/lumaprint-kde-common")

# --- Rust core: crates/ffi -> liblumazine_ffi.a ------------------------------------------
if(CMAKE_BUILD_TYPE STREQUAL "Debug")
    set(CARGO_PROFILE_ARGS "")
    set(CARGO_TARGET_SUBDIR "debug")
else()
    set(CARGO_PROFILE_ARGS "--release")
    set(CARGO_TARGET_SUBDIR "release")
endif()
set(LUMAZINE_CARGO_TARGET_DIR "${CMAKE_BINARY_DIR}/cargo-target")
set(LUMAZINE_FFI_LIB "${LUMAZINE_CARGO_TARGET_DIR}/${CARGO_TARGET_SUBDIR}/liblumazine_ffi.a")

file(GLOB_RECURSE LUMAZINE_RUST_SOURCES CONFIGURE_DEPENDS
    "${CMAKE_CURRENT_SOURCE_DIR}/Cargo.toml"
    "${CMAKE_CURRENT_SOURCE_DIR}/Cargo.lock"
    "${CMAKE_CURRENT_SOURCE_DIR}/crates/*.rs"
    "${CMAKE_CURRENT_SOURCE_DIR}/crates/*.toml"
    "${LUMAPRINT_SOURCE_DIR}/crates/*.rs"
)

add_custom_command(
    OUTPUT "${LUMAZINE_FFI_LIB}"
    COMMAND "${CARGO_EXECUTABLE}" build -p lumazine-ffi ${CARGO_PROFILE_ARGS} ${CARGO_EXTRA_ARGS}
            --target-dir "${LUMAZINE_CARGO_TARGET_DIR}"
    DEPENDS ${LUMAZINE_RUST_SOURCES}
    WORKING_DIRECTORY "${CMAKE_CURRENT_SOURCE_DIR}"
    COMMENT "Building LumaZine Rust core (lumazine-ffi)…"
    USES_TERMINAL
)
add_custom_target(lumazine_rust_ffi ALL DEPENDS "${LUMAZINE_FFI_LIB}")

# --- Qt / KF6 shell ------------------------------------------------------------------------
set(SRC apps/lumazine-kde/src)
add_executable(lumazine-kde
    ${SRC}/main.cpp
    ${SRC}/Bridge.h
    ${SRC}/Bridge.cpp
    ${SRC}/MainWindow.h
    ${SRC}/MainWindow.cpp
    ${SRC}/CanvasWindow.h
    ${SRC}/CanvasWindow.cpp
    ${SRC}/PoolDock.h
    ${SRC}/PoolDock.cpp
    ${SRC}/TextFormat.h
    ${SRC}/TextFormat.cpp
    ${SRC}/Panels.h
    ${SRC}/Panels.cpp
    ${SRC}/CalibrationDialog.h
    ${SRC}/CalibrationDialog.cpp
    apps/lumazine-kde/resources/lumazine-kde.qrc
)
add_dependencies(lumazine-kde lumazine_rust_ffi)
target_include_directories(lumazine-kde PRIVATE
    "${CMAKE_CURRENT_SOURCE_DIR}/crates/ffi/include"
    "${CMAKE_CURRENT_SOURCE_DIR}/${SRC}"
)
target_compile_definitions(lumazine-kde PRIVATE LUMAZINE_VERSION="${PROJECT_VERSION}")
target_compile_options(lumazine-kde PRIVATE -Wall -Wextra -Wpedantic)
target_link_libraries(lumazine-kde PRIVATE
    "${LUMAZINE_FFI_LIB}"
    lumaprint-kde-common
    Qt6::Core Qt6::Gui Qt6::Widgets Qt6::OpenGL
    KF6::XmlGui KF6::ConfigWidgets KF6::ColorScheme KF6::CoreAddons KF6::I18n KF6::WidgetsAddons
    PkgConfig::LCMS2 PkgConfig::WAYLAND_CLIENT ${CMAKE_DL_LIBS} Threads::Threads m
)

# LumaPrint's colour schemes (made from the egui themes, which LumaZine shares).
file(GLOB LUMAZINE_COLOR_SCHEMES CONFIGURE_DEPENDS "${LUMAPRINT_KDE_COLOR_SCHEME_DIR}/*.colors")
foreach(scheme IN LISTS LUMAZINE_COLOR_SCHEMES)
    get_filename_component(scheme_name "${scheme}" NAME)
    configure_file("${scheme}" "${CMAKE_BINARY_DIR}/share/lumazine-kde/color-schemes/${scheme_name}" COPYONLY)
endforeach()
install(FILES ${LUMAZINE_COLOR_SCHEMES} DESTINATION "${CMAKE_INSTALL_DATADIR}/lumazine-kde/color-schemes")

install(TARGETS lumazine-kde RUNTIME DESTINATION "${CMAKE_INSTALL_BINDIR}")
install(FILES apps/lumazine-kde/resources/de.colorcube.lumazine-kde.desktop
        DESTINATION "${CMAKE_INSTALL_DATADIR}/applications")
# Icon and file type under names of its own, so lumazine-kde and lumazine (egui) can be installed
# side by side from .deb packages (dpkg lets no two packages own the same file).
install(FILES share/icons/hicolor/scalable/apps/de.colorcube.lumazine.svg
        DESTINATION "${CMAKE_INSTALL_DATADIR}/icons/hicolor/scalable/apps" RENAME de.colorcube.lumazine-kde.svg)
install(FILES share/mime/packages/de.colorcube.lumazine.xml
        DESTINATION "${CMAKE_INSTALL_DATADIR}/mime/packages" RENAME de.colorcube.lumazine-kde.xml)
