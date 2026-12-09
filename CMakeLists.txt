cmake_minimum_required(VERSION 3.21)
project(duet-linux LANGUAGES CXX)

set(CMAKE_CXX_STANDARD 17)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
set(CMAKE_AUTOMOC ON)
set(CMAKE_AUTORCC ON)
if(NOT CMAKE_BUILD_TYPE)
  set(CMAKE_BUILD_TYPE Release)
endif()

find_package(Qt6 REQUIRED COMPONENTS Core Gui Network Qml Quick QuickControls2 DBus Test)

# Everything but main.cpp, shared by the app and the tests, so each source
# compiles once and a new file in src/ needs no line here.
file(GLOB duet-linux_sources CONFIGURE_DEPENDS src/*.cpp src/*.h)
list(REMOVE_ITEM duet-linux_sources ${CMAKE_SOURCE_DIR}/src/main.cpp)
add_library(duet-linux_core STATIC ${duet-linux_sources})
target_include_directories(duet-linux_core PUBLIC src)
target_link_libraries(duet-linux_core PUBLIC
  Qt6::Core Qt6::Gui Qt6::Network Qt6::Qml Qt6::Quick Qt6::QuickControls2 Qt6::DBus)
target_compile_options(duet-linux_core PUBLIC -Wall -Wextra)

add_executable(duet-linux src/main.cpp src/resources.qrc)
target_link_libraries(duet-linux PRIVATE duet-linux_core)

# The tests load the real Main.qml, so they carry the resources too.
enable_testing()
add_executable(duet-linux_tests tests/duet-linux_tests.cpp src/resources.qrc)
target_link_libraries(duet-linux_tests PRIVATE duet-linux_core Qt6::Test)
find_program(DBUS_RUN_SESSION dbus-run-session REQUIRED)
add_test(NAME duet-linux_tests COMMAND ${DBUS_RUN_SESSION} -- $<TARGET_FILE:duet-linux_tests>)
set_tests_properties(duet-linux_tests PROPERTIES ENVIRONMENT QT_QPA_PLATFORM=offscreen)

# `cmake --install build --prefix ~/.local` puts the app in the launcher
# before it is packaged; a package installs the same files under /usr.
include(GNUInstallDirs)
install(TARGETS duet-linux RUNTIME DESTINATION ${CMAKE_INSTALL_BINDIR})
install(FILES share/duet-linux.desktop DESTINATION ${CMAKE_INSTALL_DATADIR}/applications)
install(FILES share/duet-linux.svg DESTINATION ${CMAKE_INSTALL_DATADIR}/icons/hicolor/scalable/apps)
install(FILES LICENSE DESTINATION ${CMAKE_INSTALL_DATADIR}/licenses/duet-linux)
