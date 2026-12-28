REPO_ROOT := $(patsubst %/,%,$(dir $(abspath $(lastword $(MAKEFILE_LIST)))))
SCRIPTS:=./scripts

PLATFORMS := ubuntu macos

BUILD_TARGETS := $(addprefix build_, $(PLATFORMS))
CLEAN_TARGETS := $(addprefix clean_, $(PLATFORMS))

.PHONY: all clean $(BUILD_TARGETS) $(CLEAN_TARGETS)

all:
	@echo "DUMP"

# Build

$(BUILD_TARGETS): build_%:
	@echo "Building for platform: $*"
	@bash $(SCRIPTS)/build.sh $(REPOT_ROOT) --platform $*

build:
	@bash $(SCRIPTS)/build.sh $(REPOT_ROOT)

# Cleanup

$(CLEAN_TARGETS): clean_%:
	@echo "Cleaning for platform: $*"
	@bash $(SCRIPTS)/clean.sh $(REPOT_ROOT) --platform $*

clean:
	@bash $(SCRIPTS)/clean.sh $(REPOT_ROOT)
